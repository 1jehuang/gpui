//! Bounded native pipeline construction. Descriptors are copied from the upstream renderer.
//! Linux/Vulkan defaults to up to four workers after same-binary Intel startup
//! measurements (10 interleaved pairs: 287 ms serial versus 213 ms parallel).
//! Other backends retain serial construction. GPUI_PIPELINE_WORKERS=1 opts out;
//! GPUI_PIPELINE_TIMING=1 enables phase timings. Overrides are capped at four
//! and available parallelism. Web targets always use the original serial order.

use crate::wgpu_renderer::{
    STORAGE_BUFFER_SHADERS, SUBPIXEL_SHADERS, WEBGL_SHADERS, WgpuBindGroupLayouts, WgpuPipelines,
};

#[cfg(not(target_family = "wasm"))]
type Job<'a, T> = dyn Fn() -> T + Sync + 'a;
#[cfg(target_family = "wasm")]
type Job<'a, T> = dyn Fn() -> T + 'a;
type PipelineJob<'a> = Job<'a, Option<wgpu::RenderPipeline>>;

#[cfg(not(target_family = "wasm"))]
fn bounded_workers(available: usize, requested: usize) -> usize {
    available.max(1).min(requested.clamp(1, 4))
}

#[cfg(not(target_family = "wasm"))]
fn default_workers(backend: wgpu::Backend) -> usize {
    if cfg!(target_os = "linux") && backend == wgpu::Backend::Vulkan {
        4
    } else {
        1
    }
}

#[cfg(not(target_family = "wasm"))]
fn worker_count(backend: wgpu::Backend) -> usize {
    let available = std::thread::available_parallelism().map_or(1, usize::from);
    let requested = std::env::var("GPUI_PIPELINE_WORKERS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| default_workers(backend));
    bounded_workers(available, requested)
}

#[cfg(target_family = "wasm")]
fn worker_count(_backend: wgpu::Backend) -> usize {
    1
}

#[cfg(not(target_family = "wasm"))]
fn run_jobs<T: Send + Sync, const N: usize>(jobs: &[&Job<'_, T>; N], workers: usize) -> [T; N] {
    use std::sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    };

    let workers = workers.clamp(1, 4).min(N);
    if workers <= 1 {
        return std::array::from_fn(|index| jobs[index]());
    }
    let next = AtomicUsize::new(0);
    let results: [OnceLock<T>; N] = std::array::from_fn(|_| OnceLock::new());
    // The caller is one of the workers. Each scoped thread takes another job
    // as soon as it finishes, rather than waiting at a fixed batch boundary.
    let work = || loop {
        let index = next.fetch_add(1, Ordering::Relaxed);
        if index >= N {
            break;
        }
        let _ = results[index].set(jobs[index]());
    };
    std::thread::scope(|scope| {
        for _ in 1..workers {
            scope.spawn(&work);
        }
        work();
    });
    results.map(|result| result.into_inner().expect("pipeline job completed"))
}

#[cfg(target_family = "wasm")]
fn run_jobs<T, const N: usize>(jobs: &[&Job<'_, T>; N], _workers: usize) -> [T; N] {
    std::array::from_fn(|index| jobs[index]())
}

struct PhaseTiming(Option<std::time::Instant>);

impl PhaseTiming {
    fn start() -> Self {
        #[cfg(not(target_family = "wasm"))]
        let enabled = std::env::var_os("GPUI_PIPELINE_TIMING").is_some();
        #[cfg(target_family = "wasm")]
        let enabled = false;
        Self(enabled.then(std::time::Instant::now))
    }

    fn report(&self, phase: &str) {
        if let Some(start) = self.0 {
            eprintln!(
                "gpui_pipeline_timing phase={phase} elapsed_ms={:.3}",
                start.elapsed().as_secs_f64() * 1000.0
            );
        }
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
#[path = "tests/pipelines.rs"]
mod tests;

pub(crate) fn create_pipelines(
    device: &wgpu::Device,
    layouts: &WgpuBindGroupLayouts,
    surface_format: wgpu::TextureFormat,
    alpha_mode: wgpu::CompositeAlphaMode,
    path_sample_count: u32,
    dual_source_blending: bool,
    uses_webgl_instance_data: bool,
) -> WgpuPipelines {
    let timing = PhaseTiming::start();
    // Diagnostic guard: verify the device actually has
    // DUAL_SOURCE_BLENDING. We have a crash report (ZED-5G1) where a
    // feature mismatch caused a wgpu-hal abort, but we haven't
    // identified the code path that produces the mismatch. This
    // guard prevents the crash and logs more evidence.
    // Remove this check once:
    // a) We find and fix the root cause, or
    // b) There are no reports of this warning appearing for some time.
    let device_has_feature = device
        .features()
        .contains(wgpu::Features::DUAL_SOURCE_BLENDING);
    if dual_source_blending && !device_has_feature {
        log::error!(
            "BUG: dual_source_blending flag is true but device does not \
             have DUAL_SOURCE_BLENDING enabled (device features: {:?}). \
             Falling back to mono text rendering. Please report this at \
             https://github.com/zed-industries/zed/issues",
            device.features(),
        );
    }
    let dual_source_blending =
        dual_source_blending && device_has_feature && !uses_webgl_instance_data;

    let shader_source = if uses_webgl_instance_data {
        WEBGL_SHADERS
    } else {
        STORAGE_BUFFER_SHADERS
    };
    let shader_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("gpui_shaders"),
        source: wgpu::ShaderSource::Wgsl(shader_source.into()),
    });

    let subpixel_shader_module = if dual_source_blending {
        Some(device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpui_subpixel_shaders"),
            source: wgpu::ShaderSource::Wgsl(SUBPIXEL_SHADERS.into()),
        }))
    } else {
        None
    };

    timing.report("shader_modules");
    let pipeline_timing = PhaseTiming::start();

    let blend_mode = match alpha_mode {
        wgpu::CompositeAlphaMode::PreMultiplied => wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
        _ => wgpu::BlendState::ALPHA_BLENDING,
    };

    let color_target = wgpu::ColorTargetState {
        format: surface_format,
        blend: Some(blend_mode),
        write_mask: wgpu::ColorWrites::ALL,
    };

    let create_pipeline = |name: &str,
                           vs_entry: &str,
                           fs_entry: &str,
                           globals_layout: &wgpu::BindGroupLayout,
                           data_layout: &wgpu::BindGroupLayout,
                           texture_layout: Option<&wgpu::BindGroupLayout>,
                           topology: wgpu::PrimitiveTopology,
                           color_targets: &[Option<wgpu::ColorTargetState>],
                           sample_count: u32,
                           module: &wgpu::ShaderModule| {
        let mut bind_group_layouts = vec![Some(globals_layout), Some(data_layout)];
        bind_group_layouts.extend(texture_layout.map(Some));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(&format!("{name}_layout")),
            bind_group_layouts: &bind_group_layouts,
            immediate_size: 0,
        });

        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(name),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(vs_entry),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(fs_entry),
                targets: color_targets,
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: sample_count,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        })
    };

    let quads = || {
        Some(create_pipeline(
            "quads",
            "vs_quad",
            "fs_quad",
            &layouts.globals,
            &layouts.instances,
            None,
            wgpu::PrimitiveTopology::TriangleStrip,
            &[Some(color_target.clone())],
            1,
            &shader_module,
        ))
    };

    let shadows = || {
        Some(create_pipeline(
            "shadows",
            "vs_shadow",
            "fs_shadow",
            &layouts.globals,
            &layouts.instances,
            None,
            wgpu::PrimitiveTopology::TriangleStrip,
            &[Some(color_target.clone())],
            1,
            &shader_module,
        ))
    };

    let path_rasterization = || {
        Some(create_pipeline(
            "path_rasterization",
            "vs_path_rasterization",
            "fs_path_rasterization",
            &layouts.globals,
            &layouts.instances,
            None,
            wgpu::PrimitiveTopology::TriangleList,
            &[Some(wgpu::ColorTargetState {
                format: surface_format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            path_sample_count,
            &shader_module,
        ))
    };

    let paths_blend = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
    };

    let paths = || {
        Some(create_pipeline(
            "paths",
            "vs_path",
            "fs_path",
            &layouts.globals,
            &layouts.instances,
            Some(&layouts.texture),
            wgpu::PrimitiveTopology::TriangleStrip,
            &[Some(wgpu::ColorTargetState {
                format: surface_format,
                blend: Some(paths_blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            1,
            &shader_module,
        ))
    };

    let underlines = || {
        Some(create_pipeline(
            "underlines",
            "vs_underline",
            "fs_underline",
            &layouts.globals,
            &layouts.instances,
            None,
            wgpu::PrimitiveTopology::TriangleStrip,
            &[Some(color_target.clone())],
            1,
            &shader_module,
        ))
    };

    let mono_sprites = || {
        Some(create_pipeline(
            "mono_sprites",
            "vs_mono_sprite",
            "fs_mono_sprite",
            &layouts.globals,
            &layouts.instances,
            Some(&layouts.texture),
            wgpu::PrimitiveTopology::TriangleStrip,
            &[Some(color_target.clone())],
            1,
            &shader_module,
        ))
    };

    let subpixel_sprites = || {
        if let Some(subpixel_module) = &subpixel_shader_module {
            let subpixel_blend = wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Src1,
                    dst_factor: wgpu::BlendFactor::OneMinusSrc1,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
            };

            Some(create_pipeline(
                "subpixel_sprites",
                "vs_subpixel_sprite",
                "fs_subpixel_sprite",
                &layouts.globals,
                &layouts.instances,
                Some(&layouts.texture),
                wgpu::PrimitiveTopology::TriangleStrip,
                &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(subpixel_blend),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
                1,
                subpixel_module,
            ))
        } else {
            None
        }
    };

    let poly_sprites = || {
        Some(create_pipeline(
            "poly_sprites",
            "vs_poly_sprite",
            "fs_poly_sprite",
            &layouts.globals,
            &layouts.instances,
            Some(&layouts.texture),
            wgpu::PrimitiveTopology::TriangleStrip,
            &[Some(color_target.clone())],
            1,
            &shader_module,
        ))
    };

    let surfaces = || {
        Some(create_pipeline(
            "surfaces",
            "vs_surface",
            "fs_surface",
            &layouts.globals,
            &layouts.surfaces,
            None,
            wgpu::PrimitiveTopology::TriangleStrip,
            &[Some(color_target.clone())],
            1,
            &shader_module,
        ))
    };

    let jobs: [&PipelineJob<'_>; 9] = [
        &quads,
        &shadows,
        &path_rasterization,
        &paths,
        &underlines,
        &mono_sprites,
        &subpixel_sprites,
        &poly_sprites,
        &surfaces,
    ];
    let workers = worker_count(device.adapter_info().backend);
    let [
        quads,
        shadows,
        path_rasterization,
        paths,
        underlines,
        mono_sprites,
        subpixel_sprites,
        poly_sprites,
        surfaces,
    ] = run_jobs(&jobs, workers);
    pipeline_timing.report("render_pipelines");
    timing.report("total");

    WgpuPipelines {
        quads: quads.expect("required pipeline"),
        shadows: shadows.expect("required pipeline"),
        path_rasterization: path_rasterization.expect("required pipeline"),
        paths: paths.expect("required pipeline"),
        underlines: underlines.expect("required pipeline"),
        mono_sprites: mono_sprites.expect("required pipeline"),
        subpixel_sprites,
        poly_sprites: poly_sprites.expect("required pipeline"),
        surfaces: surfaces.expect("required pipeline"),
    }
}
