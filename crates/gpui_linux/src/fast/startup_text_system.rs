//! Discover system fonts concurrently with native window and graphics setup.
//!
//! The first real font operation waits for the same initialization. Font IDs,
//! fallback coverage and custom font ordering are therefore unchanged.
use anyhow::Result;
use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, Hsla, LineLayout, Pixels,
    PlatformTextSystem, RenderGlyphParams, Size, TextRenderingMode,
};
use std::{
    borrow::Cow,
    sync::{Arc, OnceLock},
};

pub(crate) struct StartupTextSystem {
    inner: Arc<OnceLock<crate::linux::CosmicTextSystem>>,
}

impl StartupTextSystem {
    pub(crate) fn new() -> Self {
        Self::with_background(
            std::env::var_os("GPUI_BACKGROUND_FONTS").as_deref() == Some(std::ffi::OsStr::new("1")),
        )
    }

    fn with_background(background: bool) -> Self {
        let inner = Arc::new(OnceLock::new());
        if background {
            let pending = inner.clone();
            // Failure to start a helper is harmless: first use initializes it.
            let _ = std::thread::Builder::new()
                .name("gpui-font-discovery".into())
                .spawn(move || {
                    pending.get_or_init(|| crate::linux::CosmicTextSystem::new("IBM Plex Sans"));
                });
        } else {
            inner.get_or_init(|| crate::linux::CosmicTextSystem::new("IBM Plex Sans"));
        }
        Self { inner }
    }

    fn ready(&self) -> &crate::linux::CosmicTextSystem {
        self.inner
            .get_or_init(|| crate::linux::CosmicTextSystem::new("IBM Plex Sans"))
    }
}

impl PlatformTextSystem for StartupTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        self.ready().add_fonts(fonts)
    }
    fn all_font_names(&self) -> Vec<String> {
        self.ready().all_font_names()
    }
    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        self.ready().font_id(descriptor)
    }
    fn prewarm_fonts(&self, ids: &[FontId]) {
        self.ready().prewarm_fonts(ids)
    }
    fn font_metrics(&self, id: FontId) -> FontMetrics {
        self.ready().font_metrics(id)
    }
    fn typographic_bounds(&self, id: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
        self.ready().typographic_bounds(id, glyph)
    }
    fn advance(&self, id: FontId, glyph: GlyphId) -> Result<Size<f32>> {
        self.ready().advance(id, glyph)
    }
    fn glyph_for_char(&self, id: FontId, ch: char) -> Option<GlyphId> {
        self.ready().glyph_for_char(id, ch)
    }
    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        self.ready().glyph_raster_bounds(params)
    }
    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        self.ready().rasterize_glyph(params, bounds)
    }
    fn layout_line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.ready().layout_line(text, size, runs)
    }
    fn recommended_rendering_mode(&self, id: FontId, size: Pixels) -> TextRenderingMode {
        self.ready().recommended_rendering_mode(id, size)
    }
    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        self.ready().glyph_dilation_for_color(color)
    }
}

#[cfg(test)]
#[path = "tests/startup_text_system.rs"]
mod tests;
