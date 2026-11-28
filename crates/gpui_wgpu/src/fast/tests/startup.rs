use super::{attempt_with_fallback, matches_compositor, vulkan_first};
use std::cell::Cell;

#[test]
fn native_fast_path_requires_explicit_linux_opt_in() {
    assert!(vulkan_first(true, Some("1"), false));
    assert!(!vulkan_first(false, Some("1"), false));
    for value in [None, Some(""), Some("0"), Some("true")] {
        assert!(!vulkan_first(true, value, false));
    }
}

#[test]
fn explicit_selection_preserves_original_cross_backend_ranking() {
    assert!(!vulkan_first(true, Some("1"), true));
}

#[test]
fn compositor_hint_must_match_known_vulkan_device() {
    assert!(matches_compositor(0x8086, 123, None));
    assert!(matches_compositor(0x8086, 123, Some((0x8086, 123))));
    assert!(!matches_compositor(0x8086, 124, Some((0x8086, 123))));
    assert!(!matches_compositor(0x1002, 123, Some((0x8086, 123))));
    assert!(!matches_compositor(0x8086, 0, Some((0x8086, 0))));
}

#[test]
fn disabled_uses_only_original_backend_policy() {
    assert_eq!(
        attempt_with_fallback(false, || panic!("must not try Vulkan-only"), || Ok(42)).unwrap(),
        42
    );
}

#[test]
fn successful_vulkan_never_initializes_gl() {
    assert_eq!(
        attempt_with_fallback(true, || Ok(7), || panic!("must not initialize GL")).unwrap(),
        7
    );
}

#[test]
fn surface_device_or_adapter_failure_retries_original_selection() {
    for phase in [
        "instance",
        "surface",
        "adapter",
        "device",
        "surface configure",
    ] {
        let calls = Cell::new(0);
        let value = attempt_with_fallback(
            true,
            || Err(anyhow::anyhow!("{phase} failed")),
            || {
                calls.set(calls.get() + 1);
                Ok(9)
            },
        )
        .unwrap();
        assert_eq!(value, 9);
        assert_eq!(calls.get(), 1);
    }
}

#[test]
fn combined_failure_preserves_both_diagnostics() {
    let error = attempt_with_fallback::<()>(
        true,
        || Err(anyhow::anyhow!("Vulkan device unavailable")),
        || Err(anyhow::anyhow!("GL surface unavailable")),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("Vulkan device unavailable"));
    assert!(error.contains("GL surface unavailable"));
}

#[test]
fn failed_attempt_resources_drop_before_fallback_starts() {
    struct Resource<'a>(&'a Cell<bool>);
    impl Drop for Resource<'_> {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    let dropped = Cell::new(false);
    attempt_with_fallback(
        true,
        || {
            let _surface = Resource(&dropped);
            Err(anyhow::anyhow!("device failed"))
        },
        || {
            assert!(dropped.get());
            Ok(())
        },
    )
    .unwrap();
}
