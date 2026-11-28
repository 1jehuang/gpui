//! Avoid the content-bounds walk for containers whose content extent is unobserved.

use crate::{Interactivity, Window};

/// `Interactivity::content_size` is crate-private. Its only readers are scroll
/// clamping (guarded by `scroll_offset`) and the inspector. Tracked handles and
/// prepaint listeners additionally observe child bounds, so retain their walk.
///
/// This does not skip child prepaint or change the element's actual bounds.
/// Conservatively keep the walk for every element while the inspector is open,
/// including picking and changes to the selected element during a frame.
#[inline]
pub(crate) fn can_skip(
    interactivity: &Interactivity,
    has_prepaint_listener: bool,
    window: &Window,
    child_count: usize,
) -> bool {
    #[cfg(any(feature = "inspector", debug_assertions))]
    let inspecting = window.inspector_enabled();
    #[cfg(not(any(feature = "inspector", debug_assertions)))]
    let inspecting = {
        let _ = window;
        false
    };
    let skip = unobserved(interactivity, has_prepaint_listener, inspecting);
    #[cfg(test)]
    if skip {
        SKIPPED_QUERIES.with(|count| count.set(count.get() + child_count));
    }
    let _ = child_count;
    skip
}

pub(super) fn unobserved(
    interactivity: &Interactivity,
    has_prepaint_listener: bool,
    inspecting: bool,
) -> bool {
    interactivity.scroll_offset.is_none()
        && interactivity.tracked_scroll_handle.is_none()
        && !has_prepaint_listener
        && !inspecting
}

#[cfg(test)]
thread_local! {
    /// Exact number of child layout queries bypassed at the Div hook.
    pub(super) static SKIPPED_QUERIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
