//! The window layout, kept across restarts in `<root>/.overbridge/gui-layout.json`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ob_gui_diff_gpui::Mode;
use ob_gui_diff_gpui::{DiffPrefs, Highlight, Signatures};
use ob_gui_views::ArmadaPanels;
use serde::{Deserialize, Serialize};

use crate::browser_panel::PageSize;
use crate::layout::Split;
use crate::sides::{Content, Sides};

/// The diff layout the user picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DiffLayout {
    Unified,
    Split,
    Words,
}

impl DiffLayout {
    pub(crate) const fn mode(self) -> Mode {
        match self {
            Self::Unified => Mode::Inline,
            Self::Split => Mode::Split,
            Self::Words => Mode::Words,
        }
    }
}

impl From<Mode> for DiffLayout {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Inline => Self::Unified,
            Mode::Split => Self::Split,
            Mode::Words => Self::Words,
        }
    }
}

/// What the window keeps. An older file lacks keys, which take defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub(crate) struct Saved {
    #[serde(flatten)]
    pub(crate) split: Split,
    #[serde(flatten)]
    pub(crate) sides: Sides,
    /// The content a one-pane window draws; an older file names it `docked`.
    #[serde(default, rename = "one-pane", alias = "docked")]
    pub(crate) single: Option<Content>,
    /// None while the width of each diff picks it.
    #[serde(default, rename = "diff-layout")]
    pub(crate) diff: Option<DiffLayout>,
    /// What every diff pane shows.
    #[serde(default, rename = "diff-view", with = "SavedPrefs")]
    pub(crate) view: DiffPrefs,
    /// The browser side's page size.
    #[serde(default, rename = "page-size")]
    pub(crate) page: PageSize,
    /// The Armada screen's diagram and list.
    #[serde(default, rename = "armada-panels")]
    pub(crate) armada: ArmadaPanels,
    /// The workspaces shown in the SDK view rather than the terminal.
    #[serde(default, rename = "sdk-view")]
    pub(crate) sdk: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DiffPrefs", rename_all = "kebab-case")]
#[expect(clippy::struct_excessive_bools, reason = "mirrors DiffPrefs")]
struct SavedPrefs {
    #[serde(default)]
    everything: bool,
    #[serde(default)]
    relaxed: bool,
    #[serde(default)]
    threads_hidden: bool,
    #[serde(default)]
    follow: bool,
    #[serde(default)]
    item_names: bool,
    #[serde(default, with = "SavedSignatures")]
    signatures: Signatures,
    #[serde(default, with = "SavedHighlight")]
    highlight: Highlight,
    #[serde(default)]
    matters: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Highlight", rename_all = "kebab-case")]
enum SavedHighlight {
    Characters,
    Words,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Signatures", rename_all = "kebab-case")]
enum SavedSignatures {
    On,
    Changed,
    Off,
}

fn file(root: &Path) -> PathBuf {
    root.join(".overbridge").join("gui-layout.json")
}

/// A missing or unreadable file is the default.
pub(crate) fn load(root: &Path) -> Saved {
    ob_fs::read_json(&file(root))
        .unwrap_or_else(|error| {
            log::warn!("layout not read: {error}");
            None
        })
        .unwrap_or_default()
}

pub(crate) fn save(root: &Path, saved: &Saved) {
    if let Err(error) = ob_fs::write_json(&file(root), saved) {
        log::warn!("layout not saved: {error}");
    }
}

#[cfg(test)]
mod tests {
    use ob_browser::{Emulation, Preset};
    use ob_gui_views::ArmadaPanel;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::sides::Side;

    #[test]
    fn a_saved_layout_loads_again_and_a_bad_file_is_the_default() {
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        let layout = Saved {
            split: Split::dragged(500.0, 1000.0),
            sides: Sides::default()
                .picked(Side::Left, Content::Shell)
                .picked(Side::Right, Content::Tasks),
            single: Some(Content::Tasks),
            diff: Some(DiffLayout::Unified),
            view: DiffPrefs {
                everything: true,
                relaxed: false,
                threads_hidden: true,
                follow: true,
                item_names: true,
                signatures: Signatures::Off,
                highlight: Highlight::Words,
                matters: true,
            },
            page: PageSize {
                preset: Preset::Custom,
                custom: Emulation::new(800, 600, false),
            },
            armada: ArmadaPanels::default()
                .resized(0.3)
                .toggled_maximise(ArmadaPanel::List),
            sdk: BTreeSet::from(["w1".to_owned()]),
        };

        let missing = load(root.path());
        save(root.path(), &layout);
        let saved = load(root.path());
        std::fs::write(file(root.path()), "{").expect("writes");
        let bad = load(root.path());

        assert_eq!(
            (missing, saved, bad),
            (Saved::default(), layout, Saved::default())
        );
    }

    #[test]
    fn a_file_with_a_docked_panel_keeps_it_picked() {
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        std::fs::write(file(root.path()), r#"{"docked":"ci"}"#).expect("writes");

        assert_eq!(
            load(root.path()),
            Saved {
                single: Some(Content::Ci),
                ..Saved::default()
            }
        );
    }

    #[test]
    fn a_file_with_a_drawer_loads_the_rest() {
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        std::fs::write(
            file(root.path()),
            r#"{"right-drawer":{"size":400.0,"shows":"proposals"},"one-pane":"ci"}"#,
        )
        .expect("writes");

        assert_eq!(
            load(root.path()),
            Saved {
                single: Some(Content::Ci),
                ..Saved::default()
            }
        );
    }

    #[test]
    fn a_file_with_only_a_split_shows_claude_and_the_diff() {
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        std::fs::write(file(root.path()), r#"{"diff":0.5}"#).expect("writes");

        assert_eq!(
            load(root.path()),
            Saved {
                split: Split::dragged(500.0, 1000.0),
                sides: Sides::default(),
                single: None,
                diff: None,
                view: DiffPrefs::default(),
                page: PageSize::default(),
                armada: ArmadaPanels::default(),
                sdk: BTreeSet::new(),
            }
        );
    }
}
