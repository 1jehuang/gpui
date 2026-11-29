use crate::{
    Bounds, DevicePixels, FontId, GlyphId, RenderGlyphParams, fast::glyphs::RecentGlyphBounds,
    point, px, size,
};

#[test]
fn recent_glyph_bounds_match_full_key_and_retry_errors() {
    let base = RenderGlyphParams {
        font_id: FontId(1),
        glyph_id: GlyphId(3),
        font_size: px(14.),
        subpixel_variant: point(1, 0),
        scale_factor: 1.25,
        is_emoji: false,
        subpixel_rendering: true,
        dilation: 0,
    };
    let mut cache = RecentGlyphBounds::default();
    for (i, key) in [
        base.clone(),
        RenderGlyphParams {
            font_id: FontId(2),
            ..base.clone()
        },
        RenderGlyphParams {
            glyph_id: GlyphId(515),
            ..base.clone()
        },
        RenderGlyphParams {
            font_size: px(15.),
            ..base.clone()
        },
        RenderGlyphParams {
            scale_factor: 2.,
            ..base.clone()
        },
        RenderGlyphParams {
            is_emoji: true,
            ..base.clone()
        },
        RenderGlyphParams {
            subpixel_rendering: false,
            ..base.clone()
        },
        RenderGlyphParams {
            dilation: 1,
            ..base.clone()
        },
        RenderGlyphParams {
            subpixel_variant: point(1, 1),
            ..base.clone()
        },
        RenderGlyphParams {
            subpixel_variant: point(2, 0),
            ..base.clone()
        },
    ]
    .into_iter()
    .enumerate()
    {
        let b = Bounds::new(
            point(DevicePixels(-2), DevicePixels(-8)),
            size(DevicePixels(i as i32), DevicePixels(9)),
        );
        // Populate the original before each single-field change.
        cache.get(&base, || Ok(b)).unwrap();
        if key != base {
            assert!(cache.get(&key, || anyhow::bail!("miss")).is_err());
        }
        assert_eq!(cache.get(&key, || Ok(b)).unwrap(), b);
        assert_eq!(
            cache.get(&key, || panic!("repeated glyph missed")).unwrap(),
            b
        );
    }
}
