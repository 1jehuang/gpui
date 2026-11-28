use super::*;

#[test]
fn early_map_only_shows_identified_normal_requested_windows() {
    assert!(enabled(true, &WindowKind::Normal, true, true));
    assert!(!enabled(false, &WindowKind::Normal, true, true));
    assert!(!enabled(true, &WindowKind::Normal, false, true));
    assert!(!enabled(true, &WindowKind::Normal, true, false));
    for kind in [WindowKind::Dialog, WindowKind::Floating, WindowKind::PopUp] {
        assert!(!enabled(true, &kind, true, true));
    }
}
