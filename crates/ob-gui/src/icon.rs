//! The app's identity: the id the desktop entry is matched by, the drawing the title bar tints, and the X11 window icon.

use std::borrow::Cow;
use std::sync::Arc;

use gpui::{AssetSource, SharedString, SvgRenderer, WindowAppearance};
use image::{Rgba, RgbaImage};

/// Matches `StartupWMClass` and the file name of `assets/overbridge.desktop`.
pub(crate) const APP_ID: &str = "overbridge";
/// The full drawing, for `gpui::svg().path(..)`, which tints it with the text colour.
const FULL_PATH: &str = "icons/full.svg";
const FULL: &[u8] = include_bytes!("../assets/icons/full.svg");
/// Turns the 24 unit drawing into 96 pixels: the renderer doubles the factor it is given.
const WINDOW_ICON_SCALE: f32 = 2.0;
const LIGHT_GLYPH: [u8; 3] = [0xdf, 0xe1, 0xe5];
const DARK_GLYPH: [u8; 3] = [0x12, 0x17, 0x1c];

pub(crate) struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok((path == FULL_PATH).then_some(Cow::Borrowed(FULL)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok((path == "icons")
            .then(|| SharedString::from(FULL_PATH))
            .into_iter()
            .collect())
    }
}

/// The X11 window icon: the full drawing, dark on a light desktop and light on a dark one. `None` leaves the window without one.
pub(crate) fn window_icon(
    renderer: &SvgRenderer,
    appearance: WindowAppearance,
) -> Option<Arc<RgbaImage>> {
    let [red, green, blue] = match appearance {
        WindowAppearance::Light | WindowAppearance::VibrantLight => DARK_GLYPH,
        WindowAppearance::Dark | WindowAppearance::VibrantDark => LIGHT_GLYPH,
    };
    let frame = renderer.render_single_frame(FULL, WINDOW_ICON_SCALE).ok()?;
    let size = frame.size(0);
    let pixels = frame.as_bytes(0)?;
    let mut icon = RgbaImage::new(
        u32::try_from(size.width.0).ok()?,
        u32::try_from(size.height.0).ok()?,
    );
    for (target, source) in icon.pixels_mut().zip(pixels.as_chunks::<4>().0) {
        *target = Rgba([red, green, blue, source[3]]);
    }
    Some(Arc::new(icon))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_desktop_entry_names_the_window_s_app_id() {
        let entry = include_str!("../assets/overbridge.desktop");

        assert!(
            entry
                .lines()
                .any(|line| line == format!("StartupWMClass={APP_ID}"))
        );
    }

    #[test]
    fn the_window_icon_contrasts_with_the_desktop() {
        let renderer = SvgRenderer::new(Arc::new(Assets));
        let cases = [
            (WindowAppearance::Light, [0x12, 0x17, 0x1c, 0xff]),
            (WindowAppearance::Dark, [0xdf, 0xe1, 0xe5, 0xff]),
        ];

        for (appearance, glyph) in cases {
            let icon = window_icon(&renderer, appearance).expect("the drawing renders");

            assert_eq!((icon.width(), icon.height()), (96, 96));
            // Inside the chair back, then the empty corner.
            assert_eq!(icon.get_pixel(48, 40).0, glyph);
            assert_eq!(icon.get_pixel(0, 0).0[3], 0);
        }
    }

    #[test]
    fn only_the_title_bar_drawing_is_served() {
        let found = Assets.load("icons/full.svg").expect("never fails");
        let missing = Assets.load("icons/other.svg").expect("never fails");

        assert!(found.is_some_and(|bytes| bytes.starts_with(b"<svg")));
        assert!(missing.is_none());
    }
}
