use super::{attempt_with_fallback, vulkan_first};
use std::cell::Cell;

#[test]
fn native_fast_path_requires_explicit_linux_opt_in() {
    assert!(vulkan_first(true, Some("1"), false, false));
    assert!(!vulkan_first(false, Some("1"), false, false));
    for value in [None, Some(""), Some("0"), Some("true")] {
        assert!(!vulkan_first(true, value, false, false));
    }
}

#[test]
fn selection_hints_preserve_original_cross_backend_ranking() {
    for (explicit_device, compositor_hint) in [(true, false), (false, true), (true, true)] {
        let enabled = vulkan_first(true, Some("1"), explicit_device, compositor_hint);
        assert!(!enabled);
        assert_eq!(
            attempt_with_fallback(
                enabled,
                || panic!("selection hints must not use Vulkan-only ranking"),
                || Ok("original ranking"),
            )
            .unwrap(),
            "original ranking",
        );
    }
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
