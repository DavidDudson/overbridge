//! The app's identity and drawings: the id the desktop entry is matched by, and the asset source that serves the title
//! bar drawing, the Lucide icons and the status glyphs.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

use crate::agent_status::AgentState;
use crate::lucide::Lucide;

/// Matches `StartupWMClass` and the file name of `assets/overbridge.desktop`.
pub(crate) const APP_ID: &str = "overbridge";
/// The full drawing, for `gpui::svg().path(..)`, which tints it with the text colour.
pub(crate) const FULL_PATH: &str = "icons/full.svg";
const FULL: &[u8] = include_bytes!("../assets/icons/full.svg");

pub(crate) struct Assets;

/// The paths the library's window buttons load, each drawn with one of our icons.
const WINDOW_CONTROLS: [(&str, Lucide); 4] = [
    ("icons/window-minimize.svg", Lucide::Minus),
    ("icons/window-maximize.svg", Lucide::Square),
    ("icons/window-restore.svg", Lucide::Copy),
    ("icons/window-close.svg", Lucide::Close),
];

/// Every drawing by the path it is served under.
fn drawings() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    std::iter::once((FULL_PATH, FULL))
        .chain(Lucide::ALL.iter().map(|icon| icon.asset()))
        .chain(WINDOW_CONTROLS.map(|(path, icon)| (path, icon.asset().1)))
        .chain(AgentState::ALL.into_iter().map(AgentState::asset))
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(drawings()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(bytes)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(drawings()
            .filter(|(name, _)| {
                name.split_once('/')
                    .is_some_and(|(folder, _)| folder == path)
            })
            .map(|(name, _)| SharedString::from(name))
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
    fn the_library_s_window_buttons_load_a_drawing() {
        use gpui_component::{IconName, IconNamed as _};

        for name in [
            IconName::WindowMinimize,
            IconName::WindowMaximize,
            IconName::WindowRestore,
            IconName::WindowClose,
        ] {
            let path = name.path();

            assert!(Assets.load(&path).expect("never fails").is_some(), "{path}");
        }
    }

    #[test]
    fn a_path_it_does_not_hold_loads_nothing() {
        let found = Assets.load("icons/full.svg").expect("never fails");
        let missing = Assets.load("icons/other.svg").expect("never fails");

        assert!(found.is_some_and(|bytes| bytes.starts_with(b"<svg")));
        assert!(missing.is_none());
    }

    #[test]
    fn every_icon_is_served_as_a_single_ink_two_pixel_drawing() {
        for icon in Lucide::ALL {
            let path = icon.asset().0;
            let bytes = Assets.load(path).expect("never fails").expect(path);
            let svg = std::str::from_utf8(&bytes).expect(path);

            assert!(svg.contains(r#"stroke="currentColor""#), "{path}");
            assert!(svg.contains(r#"stroke-width="2""#), "{path}");
            assert!(!svg.contains('#'), "{path} carries a colour of its own");
        }
    }
}
