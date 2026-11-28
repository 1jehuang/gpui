//! Same-surface, same-thread Wayland bootstrap before WGPU initialization.
//!
//! The normal queue cannot be dispatched here: open_window holds the client
//! RefCell borrow and the window is not registered yet. Temporary backend taps
//! observe configure events while forwarding every event into that queue. A
//! connection-only roundtrip reads events without running application callbacks.
//! Replay later initializes the normal frame loop, but must not ack consumed
//! configure serials a second time.
use std::{
    any::Any,
    cell::RefCell,
    fs::File,
    io::Write,
    os::fd::{AsFd, FromRawFd, OwnedFd},
    sync::Arc,
};

use gpui::{WindowKind, WindowParams};
use parking_lot::Mutex;
use wayland_backend::{
    client::{Backend, ObjectData, ObjectId},
    protocol::{Argument, Message},
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    protocol::{wl_buffer, wl_shm, wl_surface},
};
use wayland_protocols::xdg::shell::client::xdg_surface;

use crate::linux::wayland::{Globals, WaylandClientStatePtr, window::WaylandSurfaceState};

#[derive(Default)]
pub(crate) struct EarlyPresent {
    consumed_serials: RefCell<Vec<u32>>,
    buffer: Option<wl_buffer::WlBuffer>,
}

impl EarlyPresent {
    pub(crate) fn ack_configure(&self, surface: &xdg_surface::XdgSurface, serial: u32) {
        if self.should_ack(serial) {
            surface.ack_configure(serial);
        }
    }

    fn should_ack(&self, serial: u32) -> bool {
        let mut consumed = self.consumed_serials.borrow_mut();
        if let Some(index) = consumed.iter().position(|seen| *seen == serial) {
            consumed.remove(index);
            false
        } else {
            true
        }
    }
}

impl Drop for EarlyPresent {
    fn drop(&mut self) {
        if let Some(buffer) = &self.buffer {
            if buffer.is_alive() {
                buffer.destroy();
            }
        }
    }
}

// The immutable backing file is never reused, even if WGPU replaces the buffer
// before release. wl_shm_pool.destroy and closing the fd do not invalidate the
// compositor's mapping. The buffer is destroyed on release, or window teardown.
struct BootstrapBuffer;
impl Dispatch<wl_buffer::WlBuffer, BootstrapBuffer> for WaylandClientStatePtr {
    fn event(
        _: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _: &BootstrapBuffer,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            if buffer.is_alive() {
                buffer.destroy();
            }
        }
    }
}

#[derive(Default)]
struct Configure {
    pending_size: (i32, i32),
    size: (i32, i32),
    serials: Vec<u32>,
    closed: bool,
}

impl Configure {
    fn observe(&mut self, toplevel: bool, opcode: u16, args: &[Argument<ObjectId, OwnedFd>]) {
        match (toplevel, opcode, args) {
            (true, 0, [Argument::Int(width), Argument::Int(height), ..]) => {
                self.pending_size = (*width, *height);
            }
            (true, 1, _) => self.closed = true,
            (false, 0, [Argument::Uint(serial)]) => {
                self.size = self.pending_size;
                self.serials.push(*serial);
            }
            _ => {}
        }
    }
}

struct ConfigureTap {
    original: Arc<dyn ObjectData>,
    configure: Arc<Mutex<Configure>>,
    toplevel: bool,
}

impl ObjectData for ConfigureTap {
    fn event(
        self: Arc<Self>,
        backend: &Backend,
        message: Message<ObjectId, OwnedFd>,
    ) -> Option<Arc<dyn ObjectData>> {
        self.configure
            .lock()
            .observe(self.toplevel, message.opcode, &message.args);
        self.original.clone().event(backend, message)
    }

    fn destroyed(&self, id: ObjectId) {
        self.original.destroyed(id);
    }

    fn data_as_any(&self) -> &dyn Any {
        self.original.data_as_any()
    }
}

struct RestoreData {
    backend: Backend,
    id: ObjectId,
    original: Arc<dyn ObjectData>,
}

impl RestoreData {
    fn install(
        backend: &Backend,
        id: ObjectId,
        configure: &Arc<Mutex<Configure>>,
        toplevel: bool,
    ) -> anyhow::Result<Self> {
        let original = backend.get_data(id.clone())?;
        backend.set_data(
            id.clone(),
            Arc::new(ConfigureTap {
                original: original.clone(),
                configure: configure.clone(),
                toplevel,
            }),
        )?;
        Ok(Self {
            backend: backend.clone(),
            id,
            original,
        })
    }
}

impl Drop for RestoreData {
    fn drop(&mut self) {
        let _ = self
            .backend
            .set_data(self.id.clone(), self.original.clone());
    }
}

fn enabled(show: bool, kind: &WindowKind, has_app_id: bool, opt_in: bool) -> bool {
    opt_in && show && *kind == WindowKind::Normal && has_app_id
}

// A solid color does not benefit from allocating scale^2 identical pixels.
// wl_surface scale stays at its initial 1, so configured logical dimensions
// equal buffer dimensions, including on fractional/HiDPI outputs. Queued scale
// events subsequently update the normal renderer and viewport before its frame.
fn buffer_layout(configured: (i32, i32), requested: (f32, f32)) -> Option<(i32, i32, i32, i32)> {
    fn dimension(configured: i32, requested: f32) -> Option<i32> {
        if configured < 0 {
            return None;
        }
        if configured > 0 {
            return Some(configured);
        }
        if !requested.is_finite() || requested < 1.0 || requested > i32::MAX as f32 {
            return None;
        }
        Some(requested as i32)
    }
    let width = dimension(configured.0, requested.0)?;
    let height = dimension(configured.1, requested.1)?;
    let stride = width.checked_mul(4)?;
    let bytes = stride.checked_mul(height)?;
    // This optional bootstrap must never make an oversized allocation.
    (bytes <= 64 * 1024 * 1024).then_some((width, height, stride, bytes))
}

#[cfg(target_os = "linux")]
fn backing_file() -> std::io::Result<File> {
    // SAFETY: a static NUL-terminated name and valid memfd flags.
    let fd = unsafe { libc::memfd_create(c"gpui-early-present".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: memfd_create returned a new fd owned by this function.
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(not(target_os = "linux"))]
fn backing_file() -> std::io::Result<File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "native bootstrap needs memfd",
    ))
}

pub(crate) fn present(
    surface: &wl_surface::WlSurface,
    role: &mut WaylandSurfaceState,
    globals: &Globals,
    params: &WindowParams,
) {
    if !enabled(
        params.show,
        &params.kind,
        params.app_id.is_some(),
        std::env::var_os("GPUI_EARLY_PRESENT").as_deref() == Some(std::ffi::OsStr::new("1")),
    ) {
        return;
    }
    if let Err(error) = try_present(surface, role, globals, params) {
        log::debug!("Skipping native Wayland bootstrap: {error:#}");
    }
}

fn try_present(
    surface: &wl_surface::WlSurface,
    role: &mut WaylandSurfaceState,
    globals: &Globals,
    params: &WindowParams,
) -> anyhow::Result<()> {
    let WaylandSurfaceState::Xdg(xdg) = role else {
        return Ok(());
    };
    // Allocate the fd before committing anything, so unsupported systems take
    // the original path without requesting an early configure.
    let mut file = backing_file()?;
    let backend = surface
        .backend()
        .upgrade()
        .ok_or_else(|| anyhow::anyhow!("Wayland disconnected"))?;
    let connection = Connection::from_backend(backend.clone());
    let configure = Arc::new(Mutex::new(Configure::default()));
    let surface_tap = RestoreData::install(&backend, xdg.xdg_surface.id(), &configure, false)?;
    let toplevel_tap = RestoreData::install(&backend, xdg.toplevel.id(), &configure, true)?;
    if let Some(app_id) = &params.app_id {
        xdg.toplevel.set_app_id(app_id.clone());
    }
    if let Some(title) = params.titlebar.as_ref().and_then(|bar| bar.title.as_ref()) {
        xdg.toplevel.set_title(title.to_string());
    }
    // xdg-shell requires an initial bufferless commit followed by configure/ack.
    surface.commit();
    connection.roundtrip()?;
    drop(toplevel_tap);
    drop(surface_tap);
    let configure = configure.lock();
    let Some(serial) = configure
        .serials
        .last()
        .copied()
        .filter(|_| !configure.closed)
    else {
        // A compositor may defer configure beyond sync. Do not wait indefinitely
        // for it: leave the queued events and ordinary initialization untouched.
        return Ok(());
    };
    let Some((width, height, stride, bytes)) = buffer_layout(
        configure.size,
        (
            params.bounds.size.width.into(),
            params.bounds.size.height.into(),
        ),
    ) else {
        return Ok(());
    };
    let pixels = vec![0xff111318u32; bytes as usize / 4];
    file.write_all(bytemuck::cast_slice(&pixels))?;
    let pool = globals
        .shm
        .create_pool(file.as_fd(), bytes, &globals.qh, ());
    let buffer = pool.create_buffer(
        0,
        width,
        height,
        stride,
        wl_shm::Format::Xrgb8888,
        &globals.qh,
        BootstrapBuffer,
    );
    pool.destroy();
    xdg.early_present.buffer = Some(buffer.clone());
    *xdg.early_present.consumed_serials.get_mut() = configure.serials.clone();
    xdg.xdg_surface.ack_configure(serial);
    xdg.xdg_surface.set_window_geometry(0, 0, width, height);
    surface.attach(Some(&buffer), 0, 0);
    surface.damage(0, 0, width, height);
    surface.commit();
    connection.flush()?;
    if std::env::var_os("GPUI_PIPELINE_TIMING").is_some() {
        eprintln!("gpui_early_present phase=wayland_shm_committed width={width} height={height}");
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/early_wayland.rs"]
mod tests;
