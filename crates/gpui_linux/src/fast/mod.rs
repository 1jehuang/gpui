//! What gpui-fast adds to gpui_linux; see crates/gpui/src/fast/mod.rs.

#[cfg(feature = "x11")]
pub(crate) mod early_x11;

#[cfg(any(feature = "wayland", feature = "x11"))]
pub(crate) mod startup_text_system;

#[cfg(any(feature = "wayland", feature = "x11"))]
pub(crate) mod pinch;
#[cfg(feature = "wayland")]
pub(crate) mod wayland_scroll;
#[cfg(feature = "wayland")]
pub(crate) mod early_wayland;
