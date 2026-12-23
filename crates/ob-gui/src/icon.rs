//! The app's identity: the id the desktop entry is matched by and the drawing the title bar tints.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

/// Matches `StartupWMClass` and the file name of `assets/overbridge.desktop`.
pub(crate) const APP_ID: &str = "overbridge";
/// The full drawing, for `gpui::svg().path(..)`, which tints it with the text colour.
const FULL_PATH: &str = "icons/full.svg";
const FULL: &[u8] = include_bytes!("../assets/icons/full.svg");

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

#[cfg(test)]
mod tests {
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
    fn only_the_title_bar_drawing_is_served() {
        let found = Assets.load("icons/full.svg").expect("never fails");
        let missing = Assets.load("icons/other.svg").expect("never fails");

        assert!(found.is_some_and(|bytes| bytes.starts_with(b"<svg")));
        assert!(missing.is_none());
    }
}
