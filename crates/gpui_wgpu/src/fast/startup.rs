//! Native initialization instrumentation and opt-in lazy fallback-backend setup.
//! GPUI_VULKAN_FIRST=1 avoids constructing EGL until Vulkan fails. The fallback
//! is the original combined backend policy, including software adapters, rather
//! than losing a working software Vulkan renderer when GL is unavailable.

use std::time::Instant;

pub(crate) struct Phase(Option<Instant>, &'static str);

impl Phase {
    pub(crate) fn start(name: &'static str) -> Self {
        #[cfg(not(target_family = "wasm"))]
        let enabled = std::env::var_os("GPUI_PIPELINE_TIMING").is_some();
        #[cfg(target_family = "wasm")]
        let enabled = false;
        Self(enabled.then(Instant::now), name)
    }
}

impl Drop for Phase {
    fn drop(&mut self) {
        if let Some(start) = self.0 {
            eprintln!(
                "gpui_context_timing phase={} elapsed_ms={:.3}",
                self.1,
                start.elapsed().as_secs_f64() * 1000.0
            );
        }
    }
}

fn vulkan_first(linux: bool, value: Option<&str>, explicit_device: bool) -> bool {
    // Explicit selection retains the complete cross-backend preference policy.
    // Compositor hints are checked against the selected Vulkan adapter below.
    linux && value == Some("1") && !explicit_device
}

fn matches_compositor(vendor: u32, device: u32, hint: Option<(u32, u32)>) -> bool {
    hint.is_none_or(|(expected_vendor, expected_device)| {
        device != 0 && vendor == expected_vendor && device == expected_device
    })
}

fn attempt_with_fallback<T>(
    fast: bool,
    primary: impl FnOnce() -> anyhow::Result<T>,
    fallback: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    if !fast {
        return fallback();
    }
    match primary() {
        Ok(value) => Ok(value),
        Err(primary_error) => {
            log::warn!(
                "Vulkan-first graphics initialization failed: {primary_error:#}; retrying standard Vulkan/GL selection"
            );
            fallback().map_err(|error| anyhow::anyhow!("Vulkan-first attempt failed: {primary_error:#}; standard backend fallback failed: {error:#}"))
        }
    }
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn instance(
    display: Box<dyn wgpu::wgt::WgpuHasDisplayHandle>,
    backends: wgpu::Backends,
) -> wgpu::Instance {
    let _phase = Phase::start("instance");
    log::debug!("Creating graphics instance with backends {backends:?}");
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        flags: crate::fast::instance_flags::native_instance_flags(),
        backend_options: wgpu::BackendOptions::default(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        display: Some(display),
    })
}

#[cfg(not(target_family = "wasm"))]
fn create_surface<W>(
    instance: &wgpu::Instance,
    window: &W,
) -> anyhow::Result<wgpu::Surface<'static>>
where
    W: raw_window_handle::HasWindowHandle,
{
    let _phase = Phase::start("create_surface");
    let window_handle = window
        .window_handle()
        .map_err(|error| anyhow::anyhow!("Failed to get window handle: {error}"))?;
    let target = wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_display_handle: None,
        raw_window_handle: window_handle.as_raw(),
    };
    // Same native-window lifetime contract as WgpuRenderer::new: its caller
    // keeps the native window alive until the renderer/surface has been dropped.
    unsafe { instance.create_surface_unsafe(target) }
        .map_err(|error| anyhow::anyhow!("Failed to create surface: {error}"))
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn prepare_surface<W>(
    shared: &crate::wgpu_renderer::GpuContext,
    window: &W,
    hint: Option<crate::CompositorGpuHint>,
) -> anyhow::Result<wgpu::Surface<'static>>
where
    W: raw_window_handle::HasWindowHandle
        + raw_window_handle::HasDisplayHandle
        + std::fmt::Debug
        + Send
        + Sync
        + Clone
        + 'static,
{
    // Never replace a context behind another live window or its atlas. The
    // existing instance remains the authority for subsequent window surfaces.
    if let Some(context) = shared.borrow().as_ref() {
        let surface = create_surface(&context.instance, window)?;
        context.check_compatible_with_surface(&surface)?;
        return Ok(surface);
    }

    let enabled = vulkan_first(
        cfg!(target_os = "linux"),
        std::env::var("GPUI_VULKAN_FIRST").ok().as_deref(),
        std::env::var_os("ZED_DEVICE_ID").is_some(),
    );
    let (context, surface) = attempt_with_fallback(
        enabled,
        || {
            let instance = instance(Box::new(window.clone()), wgpu::Backends::VULKAN);
            let surface = create_surface(&instance, window)?;
            // Avoid selecting software Vulkan ahead of working hardware GL.
            // The original fallback still allows software when necessary.
            let context = crate::WgpuContext::new_rejecting_software(instance, &surface, hint)?;
            let info = context.adapter.get_info();
            anyhow::ensure!(
                matches_compositor(
                    info.vendor,
                    info.device,
                    hint.map(|hint| (hint.vendor_id, hint.device_id))
                ),
                "Vulkan adapter does not match compositor GPU; preserve cross-backend selection"
            );
            Ok((context, surface))
        },
        || {
            let instance = crate::WgpuContext::instance(Box::new(window.clone()));
            let surface = create_surface(&instance, window)?;
            let context = crate::WgpuContext::new(instance, &surface, hint)?;
            Ok((context, surface))
        },
    )?;
    // Commit only a fully validated context. Failed attempts drop their surface
    // before creating the fallback, so the native window is not double-bound.
    *shared.borrow_mut() = Some(context);
    Ok(surface)
}

pub(crate) fn configure_surface(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) {
    let _phase = Phase::start("final_surface_configure");
    surface.configure(device, config);
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn configure_test_surface(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) {
    let _phase = Phase::start("surface_test_configure");
    surface.configure(device, config);
}

#[cfg(test)]
#[path = "tests/startup.rs"]
mod tests;
