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
fn replacement_resources_start_a_new_presentation_cycle() {
    let old = Presentation::default();
    old.clear_presented.set(true);
    old.scene_presented.set(true);
    let recovered = Presentation::default();
    assert!(recovered.needs_clear(true));
    assert!(!recovered.scene_presented.get());
}
