use super::{Presentation, enabled_for};

#[test]
fn early_present_requires_exact_linux_opt_in() {
    assert!(enabled_for(true, Some("1")));
    for value in [None, Some(""), Some("0"), Some("true"), Some("2")] {
        assert!(!enabled_for(true, value));
    }
    assert!(!enabled_for(false, Some("1")));
}

#[test]
fn loading_is_once_and_normal_scene_remains_pending() {
    let presentation = Presentation::default();
    assert!(presentation.needs_clear(true));
    assert!(!presentation.needs_clear(false));
    // A failed acquisition never calls prepare_frame, hence never advances state.
    assert!(presentation.needs_clear(true));
    presentation.clear_presented.set(true);
    assert!(!presentation.needs_clear(true));
    assert!(!presentation.scene_presented.get());
    assert!(!presentation.scene_presented.replace(true));
    assert!(presentation.scene_presented.replace(true));
}

#[test]
fn loading_background_matches_host_rgb_with_or_without_srgb_conversion() {
    for srgb in [false, true] {
        let color = super::loading_color(srgb);
        assert_eq!(color.a, 1.0);
        for (channel, byte) in [(color.r, 0x11), (color.g, 0x13), (color.b, 0x18)] {
            let encoded = if srgb {
                1.055 * channel.powf(1.0 / 2.4) - 0.055
            } else {
                channel
            };
            assert!((encoded * 255.0 - f64::from(byte)).abs() < 0.0001);
        }
    }
}

#[test]
fn loading_shader_parses_validates_and_needs_no_resources() {
    let module = naga::front::wgsl::parse_str(super::LOADING_SHADER).unwrap();
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .unwrap();
    assert!(module.global_variables.is_empty());
    assert_eq!(module.entry_points.len(), 2);
}

#[test]
fn loading_pill_stays_within_even_tiny_surfaces() {
    for (width, height) in [
        (1, 1),
        (1, 1000),
        (1000, 1),
        (80, 40),
        (1440, 900),
        (16384, 16384),
    ] {
        for step in 0..360 {
            let [x, y, w, h] = super::loading_viewport(width, height, f64::from(step) / 100.0);
            assert!(x >= 0.0 && y >= 0.0);
            assert!(w > 0.0 && h > 0.0);
            assert!(x + w <= width as f32 && y + h <= height as f32);
            assert!((w / h - 10.0).abs() < 0.001);
        }
    }
}

#[test]
fn loading_pill_moves_visibly_without_resizing() {
    let initial = super::loading_viewport(1440, 900, 0.0);
    let peak = super::loading_viewport(1440, 900, 0.45);
    let trough = super::loading_viewport(1440, 900, 1.35);
    assert!(peak[0] - initial[0] > 70.0);
    assert!(initial[0] - trough[0] > 70.0);
    assert_eq!(&initial[1..], &peak[1..]);
}

#[cfg(target_os = "linux")]
mod background {
    use super::super::Background;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn pending_polls_do_not_run_recipe_and_ready_is_delivered_once() {
        let calls = Arc::new(AtomicUsize::new(0));
        let worker_calls = calls.clone();
        let mut job = None;
        let compiler = Background::start_with(
            Box::new(move || {
                worker_calls.fetch_add(1, Ordering::SeqCst);
                42
            }),
            |work| {
                job = Some(work);
                Ok(())
            },
        );
        for _ in 0..10 {
            assert_eq!(compiler.poll(), Ok(None));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        job.take().unwrap()();
        assert_eq!(compiler.poll(), Ok(Some(42)));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(compiler.poll().is_err());
    }

    #[test]
    fn spawn_failure_runs_original_recipe_synchronously_once() {
        let calls = Arc::new(AtomicUsize::new(0));
        let worker_calls = calls.clone();
        let compiler = Background::start_with(
            Box::new(move || {
                worker_calls.fetch_add(1, Ordering::SeqCst);
                7
            }),
            |_work| Err(std::io::Error::other("injected spawn failure")),
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(compiler.poll(), Ok(Some(7)));
    }

    #[test]
    fn compiler_panic_is_delivered_as_failure_not_pending() {
        let compiler =
            Background::<()>::start_with(Box::new(|| panic!("injected compile failure")), |work| {
                work();
                Ok(())
            });
        assert_eq!(compiler.poll(), Err("injected compile failure".into()));
    }

    #[test]
    fn disconnected_worker_is_an_error_not_an_indefinite_spinner() {
        let compiler = Background::start_with(Box::new(|| 1), |_work| Ok(()));
        assert!(compiler.poll().unwrap_err().contains("disconnected"));
    }

    struct Dropped(Arc<AtomicUsize>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn dropping_pending_receiver_does_not_join_and_discards_late_resources() {
        let drops = Arc::new(AtomicUsize::new(0));
        let worker_drops = drops.clone();
        let mut job = None;
        let compiler = Background::start_with(Box::new(move || Dropped(worker_drops)), |work| {
            job = Some(work);
            Ok(())
        });
        drop(compiler);
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        job.take().unwrap()();
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn dropping_completed_receiver_releases_unconsumed_resources() {
        let drops = Arc::new(AtomicUsize::new(0));
        let worker_drops = drops.clone();
        let compiler = Background::start_with(Box::new(move || Dropped(worker_drops)), |work| {
            work();
            Ok(())
        });
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        drop(compiler);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn real_thread_does_not_block_ui_while_recipe_is_pending() {
        let (release, blocked) = std::sync::mpsc::channel();
        let (started, running) = std::sync::mpsc::channel();
        let compiler = Background::start(Box::new(move || {
            started.send(()).unwrap();
            blocked.recv().unwrap();
            9
        }));
        running
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(compiler.poll(), Ok(None));
        release.send(()).unwrap();
        assert_eq!(
            compiler
                .receiver
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap(),
            Ok(9)
        );
    }
}

#[test]
fn replacement_resources_start_a_new_presentation_cycle() {
    let old = Presentation::default();
    old.clear_presented.set(true);
    old.scene_presented.set(true);
    let recovered = Presentation::default();
    assert!(recovered.needs_clear(true));
    assert!(!recovered.scene_presented.get());
}
