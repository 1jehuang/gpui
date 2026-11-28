//! Opt-in Linux loading presentation while bounded scene pipeline compilation runs.
//!
//! Only cloned device/layout handles cross threads, never a native surface. The
//! UI first presents an opaque shaderless clear, then a tiny animated loading pill.
//! It polls scene readiness without waiting.
//! Dropping resources abandons the result without joining the compiler thread.
//! Platform callers must schedule another frame when `needs_redraw()` is set.

use crate::wgpu_renderer::{WgpuBindGroupLayouts, WgpuPipelines, WgpuRenderer};
use std::{
    cell::{Cell, OnceCell, RefCell},
    ops::Deref,
    time::Instant,
};

#[cfg(target_os = "linux")]
type Recipe<T> = Box<dyn FnOnce() -> T + Send>;
#[cfg(not(target_os = "linux"))]
type Recipe<T> = Box<dyn FnOnce() -> T>;

#[cfg(target_os = "linux")]
struct Background<T> {
    receiver: std::sync::mpsc::Receiver<Result<T, String>>,
}

#[cfg(target_os = "linux")]
impl<T: Send + 'static> Background<T> {
    fn start(recipe: Recipe<T>) -> Self {
        Self::start_with(recipe, |job| {
            std::thread::Builder::new()
                .name("gpui-pipeline-loader".into())
                .spawn(job)
                .map(drop)
        })
    }

    fn start_with(
        recipe: Recipe<T>,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
    ) -> Self {
        use std::sync::{Arc, Mutex, mpsc};
        let (sender, receiver) = mpsc::channel();
        // Keep ownership recoverable if the OS cannot create the thread.
        let recipe = Arc::new(Mutex::new(Some(recipe)));
        let worker_recipe = recipe.clone();
        let worker_sender = sender.clone();
        let run = |recipe: Recipe<T>| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(recipe)).map_err(|payload| {
                payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_else(|| "pipeline compiler panicked without a message".into())
            })
        };
        if let Err(error) = spawn(Box::new(move || {
            let recipe = worker_recipe
                .lock()
                .unwrap()
                .take()
                .expect("compiler recipe");
            // The receiver may have been dropped during device recovery/window close.
            let _ = worker_sender.send(run(recipe));
        })) {
            log::warn!(
                "cannot start background pipeline compiler: {error}; compiling synchronously"
            );
            let recipe = recipe
                .lock()
                .unwrap()
                .take()
                .expect("unstarted compiler recipe");
            let _ = sender.send(run(recipe));
        }
        Self { receiver }
    }

    fn poll(&self) -> Result<Option<T>, String> {
        match self.receiver.try_recv() {
            Ok(result) => result.map(Some),
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("background pipeline compiler disconnected without a result".into())
            }
        }
    }
}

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
    loading: OnceCell<wgpu::RenderPipeline>,
    build: RefCell<Option<Recipe<WgpuPipelines>>>,
    #[cfg(target_os = "linux")]
    background: RefCell<Option<Background<WgpuPipelines>>>,
    deferred: bool,
    presentation: Presentation,
    started: Instant,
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
            loading: OnceCell::new(),
            build: RefCell::new(Some(Box::new(move || {
                crate::fast::pipelines::create_pipelines(
                    &device,
                    &layouts,
                    format,
                    alpha,
                    samples,
                    dual_source,
                    webgl,
                )
            }))),
            #[cfg(target_os = "linux")]
            background: RefCell::new(None),
            deferred,
            presentation: Presentation::default(),
            started: Instant::now(),
            timing: std::env::var_os("GPUI_PIPELINE_TIMING")
                .is_some()
                .then(Instant::now),
        };
        if !deferred {
            result.report("deferred_compile_start");
            let recipe = result.build.borrow_mut().take().expect("pipeline recipe");
            let _ = result.ready.set(recipe());
            result.report("deferred_compile_complete");
        }
        result
    }

    fn start_background(&self) {
        #[cfg(target_os = "linux")]
        if let Some(recipe) = self.build.borrow_mut().take() {
            self.report("deferred_compile_start");
            *self.background.borrow_mut() = Some(Background::start(recipe));
        }
    }

    fn poll_ready(&self) -> bool {
        if self.ready.get().is_some() {
            return true;
        }
        #[cfg(target_os = "linux")]
        {
            let result = self.background.borrow().as_ref().map(Background::poll);
            match result {
                Some(Ok(Some(pipelines))) => {
                    let _ = self.ready.set(pipelines);
                    self.background.borrow_mut().take();
                    self.report("deferred_compile_complete");
                    return true;
                }
                Some(Err(error)) => {
                    self.report("deferred_compile_failed");
                    log::error!("background pipeline compilation failed: {error}");
                    // Match synchronous compilation failure instead of silently spinning.
                    panic!("background pipeline compilation failed: {error}");
                }
                _ => {}
            }
        }
        false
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
        self.ready
            .get()
            .expect("scene pipelines must be ready before drawing")
    }
}

// Standalone, no buffers, bind groups, fonts, or full-scene shaders. A capsule
// in a fixed 10:1 viewport makes the indicator visible even before UI layout.
const LOADING_SHADER: &str = r#"
struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}
@vertex fn vs_main(@builtin(vertex_index) index: u32) -> Vertex {
    let positions = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    var out: Vertex;
    out.position = vec4(positions[index], 0.0, 1.0);
    out.uv = positions[index] * 0.5 + 0.5;
    return out;
}
@fragment fn fs_main(in: Vertex) -> @location(0) vec4<f32> {
    let p = (in.uv - 0.5) * vec2(10.0, 1.0);
    let distance = length(vec2(max(abs(p.x) - 4.5, 0.0), p.y)) - 0.5;
    let coverage = 1.0 - smoothstep(-fwidth(distance), 0.0, distance);
    return vec4(0.56, 0.58, 0.62, coverage * 0.85);
}
"#;

fn create_loading_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("early_loading_pill"),
        source: wgpu::ShaderSource::Wgsl(LOADING_SHADER.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("early_loading_pill"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

// Match the host/X11 rgb(0x111318), including sRGB framebuffer conversion.
fn loading_color(srgb: bool) -> wgpu::Color {
    let channel = |byte: u8| {
        let value = f64::from(byte) / 255.0;
        if srgb {
            ((value + 0.055) / 1.055).powf(2.4)
        } else {
            value
        }
    };
    wgpu::Color {
        r: channel(0x11),
        g: channel(0x13),
        b: channel(0x18),
        a: 1.0,
    }
}

fn loading_viewport(width: u32, height: u32, elapsed: f64) -> [f32; 4] {
    let width = width as f32;
    let height = height as f32;
    let pill_width = 120.0_f32.min(width * 0.3).min(height * 5.0);
    let pill_height = pill_width / 10.0;
    let travel = (width - pill_width).min(160.0);
    let phase = (elapsed * std::f64::consts::TAU / 1.8).sin() as f32;
    let x = (width - pill_width) * 0.5 + phase * travel * 0.5;
    let y = ((height - pill_height) * 0.6).max(0.0);
    [x, y, pill_width, pill_height]
}

pub(crate) fn prepare_frame(
    renderer: &mut WgpuRenderer,
    frame: wgpu::SurfaceTexture,
) -> Option<wgpu::SurfaceTexture> {
    let resources = renderer.resources();
    let pipelines = &resources.pipelines;
    if !pipelines.presentation.needs_clear(pipelines.deferred) && pipelines.poll_ready() {
        return Some(frame);
    }

    // Never compile the loading shader on the first frame, nor when the main
    // pipelines are ready. Native surface operations stay on this UI thread.
    let loading = pipelines.presentation.clear_presented.get().then(|| {
        pipelines.loading.get_or_init(|| {
            pipelines.report("loading_compile_start");
            let pipeline = create_loading_pipeline(&resources.device, frame.texture.format());
            pipelines.report("loading_compile_complete");
            pipeline
        })
    });
    let view = frame
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = resources
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("early_loading_clear"),
        });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("early_loading_clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(loading_color(frame.texture.format().is_srgb())),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let Some(loading) = loading {
            let width = frame.texture.width();
            let height = frame.texture.height();
            let [x, y, w, h] =
                loading_viewport(width, height, pipelines.started.elapsed().as_secs_f64());
            pass.set_pipeline(loading);
            pass.set_viewport(x, y, w, h, 0.0, 1.0);
            pass.set_scissor_rect(0, 0, width, height);
            pass.draw(0..3, 0..1);
        }
    }
    resources.queue.submit(std::iter::once(encoder.finish()));
    frame.present();
    if !pipelines.presentation.clear_presented.replace(true) {
        pipelines.report("clear_presented");
        // Start only after the actual surface has been presented once.
        pipelines.start_background();
    } else {
        pipelines.report("loading_presented");
    }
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
