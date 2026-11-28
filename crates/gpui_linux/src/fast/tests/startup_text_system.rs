use super::*;

#[test]
fn background_and_serial_discovery_preserve_font_catalog() {
    let serial = StartupTextSystem::with_background(false);
    let background = StartupTextSystem::with_background(true);
    assert_eq!(serial.all_font_names(), background.all_font_names());
    assert!(serial.inner.get().is_some());
    assert!(background.inner.get().is_some());
}

#[test]
fn concurrent_first_use_observes_one_text_system() {
    let system = StartupTextSystem::with_background(true);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| system.ready() as *const _ as usize))
            .collect();
        let first = system.ready() as *const _ as usize;
        for handle in handles {
            assert_eq!(handle.join().unwrap(), first);
        }
    });
}

#[test]
fn first_use_initializes_if_worker_was_unavailable() {
    let system = StartupTextSystem {
        inner: Arc::new(OnceLock::new()),
    };
    assert!(system.inner.get().is_none());
    system.add_fonts(Vec::new()).unwrap();
    assert!(system.inner.get().is_some());
    let first = system.ready() as *const _;
    assert_eq!(system.ready() as *const _, first);
}
