//! Opt-in Linux first presentation without compiling any scene pipelines.
//!
//! GPUI_EARLY_PRESENT=1 presents an opaque loading clear on the real surface.
//! The next scheduled draw compiles using the existing bounded pipeline builder
//! and draws the actual scene. No background thread owns a native surface, and
//! normal device recovery drops the lazy recipe together with other resources.
//! Platform callers must schedule another frame when `needs_redraw()` is set.

use crate::wgpu_renderer::{WgpuBindGroupLayouts, WgpuPipelines, WgpuRenderer};
use std::{
    cell::{Cell, OnceCell},
    ops::Deref,
    time::Instant,
};

fn enabled_for(linux: bool, value: Option<&str>) -> bool {
    linux && value == Some("1")
}

#[derive(Default)]
struct Presentation {
    clear_presented: Cell<bool>,
    scene_presented: Cell<bool>,
}

impl Presentation {
    fn needs_clear(&self, deferred: bool) -> bool {
        deferred && !self.clear_presented.get()
    }
}

pub(crate) struct Pipelines {
    ready: OnceCell<WgpuPipelines>,
    build: Box<dyn Fn() -> WgpuPipelines>,
    deferred: bool,
    presentation: Presentation,
    timing: Option<Instant>,
}

impl Pipelines {
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &WgpuBindGroupLayouts,
        format: wgpu::TextureFormat,
        alpha: wgpu::CompositeAlphaMode,
        samples: u32,
        dual_source: bool,
        webgl: bool,
    ) -> Self {
        let deferred = enabled_for(
            cfg!(target_os = "linux"),
            std::env::var("GPUI_EARLY_PRESENT").ok().as_deref(),
        );
        let device = device.clone();
        let layouts = WgpuBindGroupLayouts {
            globals: layouts.globals.clone(),
            instances: layouts.instances.clone(),
            texture: layouts.texture.clone(),
            surfaces: layouts.surfaces.clone(),
        };
        let result = Self {
            ready: OnceCell::new(),
            build: Box::new(move || {
                crate::fast::pipelines::create_pipelines(
                    &device,
                    &layouts,
                    format,
                    alpha,
                    samples,
                    dual_source,
                    webgl,
                )
            }),
            deferred,
            presentation: Presentation::default(),
            timing: std::env::var_os("GPUI_PIPELINE_TIMING")
                .is_some()
                .then(Instant::now),
        };
        if !deferred {
            result.ensure_ready();
        }
        result
    }

    fn ensure_ready(&self) -> &WgpuPipelines {
        self.ready.get_or_init(|| {
            self.report("deferred_compile_start");
            let pipelines = (self.build)();
            self.report("deferred_compile_complete");
            pipelines
        })
    }

    fn report(&self, phase: &str) {
        if let Some(start) = self.timing {
            eprintln!(
                "gpui_early_present phase={phase} elapsed_ms={:.3} deferred={}",
                start.elapsed().as_secs_f64() * 1000.0,
                self.deferred
            );
        }
    }
}

impl Deref for Pipelines {
    type Target = WgpuPipelines;

    fn deref(&self) -> &Self::Target {
        self.ensure_ready()
    }
}

pub(crate) fn prepare_frame(
    renderer: &mut WgpuRenderer,
    frame: wgpu::SurfaceTexture,
) -> Option<wgpu::SurfaceTexture> {
    let resources = renderer.resources();
    let pipelines = &resources.pipelines;
    if !pipelines.presentation.needs_clear(pipelines.deferred) {
        pipelines.ensure_ready();
        return Some(frame);
    }

    let view = frame
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = resources
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("early_loading_clear"),
        });
    {
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("early_loading_clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.012,
                        g: 0.012,
                        b: 0.016,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }
    resources.queue.submit(std::iter::once(encoder.finish()));
    frame.present();
    pipelines.presentation.clear_presented.set(true);
    pipelines.report("clear_presented");
    renderer.needs_redraw = true;
    None
}

pub(crate) fn scene_presented(renderer: &WgpuRenderer) {
    let pipelines = &renderer.resources().pipelines;
    if !pipelines.presentation.scene_presented.replace(true) {
        pipelines.report("scene_presented");
    }
}

#[cfg(test)]
#[path = "tests/early_present.rs"]
mod tests;
