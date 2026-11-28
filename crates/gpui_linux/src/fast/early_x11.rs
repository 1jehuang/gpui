//! Map an explicitly requested normal X11 window before graphics initialization.
//! The X server paints the opaque loading background immediately. WM_CLASS is
//! installed first, so application rules still apply to the first map request.
use gpui::WindowKind;
use x11rb::{
    connection::Connection,
    protocol::xproto::{self, ConnectionExt},
    wrapper::ConnectionExt as _,
};

fn enabled(show: bool, kind: &WindowKind, has_app_id: bool, opt_in: bool) -> bool {
    opt_in && show && *kind == WindowKind::Normal && has_app_id
}

pub(crate) fn present<C: Connection>(
    connection: &C,
    window: xproto::Window,
    show: bool,
    kind: &WindowKind,
    app_id: Option<&str>,
) -> anyhow::Result<()> {
    if !enabled(
        show,
        kind,
        app_id.is_some(),
        std::env::var_os("GPUI_EARLY_PRESENT").as_deref() == Some(std::ffi::OsStr::new("1")),
    ) {
        return Ok(());
    }
    let app_id = app_id.unwrap();
    let mut class = Vec::with_capacity(app_id.len() * 2 + 2);
    class.extend_from_slice(app_id.as_bytes());
    class.push(0);
    class.extend_from_slice(app_id.as_bytes());
    class.push(0);
    connection
        .change_property8(
            xproto::PropMode::REPLACE,
            window,
            xproto::AtomEnum::WM_CLASS,
            xproto::AtomEnum::STRING,
            &class,
        )?
        .check()?;
    connection
        .change_window_attributes(
            window,
            &xproto::ChangeWindowAttributesAux::new().background_pixel(0xff111318),
        )?
        .check()?;
    connection.map_window(window)?.check()?;
    connection.flush()?;
    if std::env::var_os("GPUI_PIPELINE_TIMING").is_some() {
        eprintln!("gpui_early_present phase=x11_loading_mapped");
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/early_x11.rs"]
mod tests;
