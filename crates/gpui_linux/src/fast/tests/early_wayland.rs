use super::{Configure, EarlyPresent, backing_file, buffer_layout, enabled};
use gpui::WindowKind;
use std::{cell::RefCell, io::Write};
use wayland_backend::protocol::Argument;

#[test]
fn stalled_compositor_does_not_block_bootstrap() {
    use std::{
        os::unix::net::UnixStream,
        time::{Duration, Instant},
    };
    let (socket, _peer) = UnixStream::pair().unwrap();
    let connection = wayland_client::Connection::from_socket(socket).unwrap();
    let start = Instant::now();
    super::wait_for_configure(
        &connection,
        &parking_lot::Mutex::new(Configure::default()),
        Duration::from_millis(2),
    )
    .unwrap();
    assert!(start.elapsed() < Duration::from_secs(1));
    // The timeout must cancel its read preparation, so ordinary dispatch can resume.
    assert!(connection.prepare_read().is_some());
}

#[test]
fn backend_tap_observes_and_forwards_without_dispatching_application() {
    use std::{os::unix::net::UnixStream, sync::Arc, time::Duration};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, protocol::wl_callback};
    struct State(Vec<u32>);
    impl Dispatch<wl_callback::WlCallback, ()> for State {
        fn event(
            state: &mut Self,
            _: &wl_callback::WlCallback,
            event: wl_callback::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_callback::Event::Done { callback_data } = event {
                state.0.push(callback_data);
            }
        }
    }
    let (socket, mut peer) = UnixStream::pair().unwrap();
    let connection = Connection::from_socket(socket).unwrap();
    let mut queue = connection.new_event_queue::<State>();
    let configure = Arc::new(parking_lot::Mutex::new(Configure::default()));
    let callback: wl_callback::WlCallback = connection
        .display()
        .send_constructor(
            wayland_client::protocol::wl_display::Request::Sync {},
            Arc::new(super::ConfigureTap {
                original: queue.handle().make_data::<wl_callback::WlCallback, _>(()),
                configure: configure.clone(),
                toplevel: false,
            }),
        )
        .unwrap();
    // wl_callback.done and xdg_surface.configure both encode opcode 0 + uint.
    // This exercises the real backend tap/queue forwarding with a socket peer,
    // without creating any native surface or running a compositor.
    for value in [callback.id().protocol_id(), 12u32 << 16, 1234] {
        peer.write_all(&value.to_ne_bytes()).unwrap();
    }
    super::wait_for_configure(&connection, &configure, Duration::from_millis(20)).unwrap();
    assert_eq!(configure.lock().serials, [1234]);
    drop(super::FinishCapture(configure.clone()));
    assert!(configure.lock().finished);
    let mut state = State(Vec::new());
    queue.dispatch_pending(&mut state).unwrap();
    assert_eq!(state.0, [1234]);
}

#[test]
fn bootstrap_requires_explicit_visible_normal_window() {
    assert!(enabled(true, &WindowKind::Normal, true, true));
    assert!(!enabled(false, &WindowKind::Normal, true, true));
    assert!(!enabled(true, &WindowKind::Normal, false, true));
    assert!(!enabled(true, &WindowKind::Normal, true, false));
    assert!(!enabled(true, &WindowKind::Floating, true, true));
    assert!(!enabled(true, &WindowKind::Dialog, true, true));
}

#[test]
fn configured_dimensions_override_requested_dimensions_independently() {
    assert_eq!(
        buffer_layout((800, 600), (1000., 700.)),
        Some((800, 600, 3200, 1920000))
    );
    assert_eq!(
        buffer_layout((0, 600), (1000., 700.)),
        Some((1000, 600, 4000, 2400000))
    );
    assert_eq!(
        buffer_layout((800, 0), (1000., 700.)),
        Some((800, 700, 3200, 2240000))
    );
    assert_eq!(buffer_layout((0, 0), (1., 1.)), Some((1, 1, 4, 4)));
}

#[test]
fn unsupported_sizes_fall_back_without_allocation() {
    for configured in [(-1, 1), (1, -1), (i32::MAX, 1), (1, i32::MAX), (8192, 8192)] {
        assert!(buffer_layout(configured, (640., 480.)).is_none());
    }
    for requested in [0., -1., f32::NAN, f32::INFINITY, f32::MAX] {
        assert!(buffer_layout((0, 0), (requested, 480.)).is_none());
        assert!(buffer_layout((0, 0), (640., requested)).is_none());
    }
}

#[test]
fn configure_serial_seals_size_and_tracks_all_consumed_serials() {
    let mut configure = Configure::default();
    configure.observe(true, 0, &[Argument::Int(800), Argument::Int(600)]);
    assert!(configure.serials.is_empty());
    configure.observe(false, 0, &[Argument::Uint(u32::MAX)]);
    assert_eq!(configure.size, (800, 600));
    configure.observe(true, 0, &[Argument::Int(1200), Argument::Int(900)]);
    assert_eq!(configure.size, (800, 600));
    configure.observe(false, 0, &[Argument::Uint(0)]);
    assert_eq!(configure.size, (1200, 900));
    // Serial wrap must not be compared numerically.
    assert_eq!(configure.serials, [u32::MAX, 0]);
    configure.observe(true, 1, &[]);
    assert!(configure.closed);
}

#[test]
fn replay_suppresses_only_consumed_serials_once() {
    let early = EarlyPresent {
        consumed_serials: RefCell::new(vec![u32::MAX, 0]),
        buffer: None,
        configure: None,
    };
    assert!(!early.should_ack(u32::MAX));
    assert!(!early.should_ack(0));
    assert!(early.should_ack(1));
    assert!(early.should_ack(u32::MAX));
    assert!(early.consumed_serials.borrow().is_empty());
    assert!(EarlyPresent::default().should_ack(42));
}

#[test]
fn no_configure_is_not_a_valid_bootstrap() {
    let mut configure = Configure::default();
    configure.observe(true, 2, &[Argument::Int(640), Argument::Int(480)]);
    assert!(configure.serials.is_empty());
    assert_eq!(configure.size, (0, 0));
}

#[cfg(target_os = "linux")]
#[test]
fn anonymous_backing_contains_exact_opaque_native_endian_pixels() {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = backing_file().unwrap();
    let pixels = [0xff111318u32; 4];
    file.write_all(bytemuck::cast_slice(&pixels)).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, 0xff111318u32.to_ne_bytes().repeat(4));
    assert_eq!(file.metadata().unwrap().len(), 16);
}
