//! The Changelog screen's window side: the entries built into this window and what the user has seen of them,
//! kept in `<root>/.overbridge/gui-changelog.json`.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{AnyElement, Context, ScrollHandle, Window};
use ob_gui_views::{ChangelogNote, ChangelogPane, ChangelogSeen, ChangelogSide, ViewKey};

use super::{Shell, header_row};
use crate::changelog_view::{self, OnSide};
use crate::controls::view_header::ViewHeader;
use crate::tabs::Tab;

/// The pane and what was seen of it, which is written back only with `keep`.
pub(super) fn load(root: &Path, keep: bool) -> (ChangelogPane, State) {
    let entries = ChangelogPane::new(notes());
    let state = State::load(root, keep, &entries);
    (entries, state)
}

/// Marks the screen against what was seen, then counts it as seen.
pub(super) fn open(shell: &mut Shell) {
    let pane = shell.tabs.changelog_pane();
    pane.open(&shell.changelog.seen);
    shell.scrolls.panes.changelog_news = ScrollHandle::new();
    shell.scrolls.panes.changelog_technical = ScrollHandle::new();
    see(shell);
}

pub(super) fn toggle(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.toggle_tab(Tab::Changelog, window, cx);
    cx.notify();
}

/// A releases read that lands on the open screen is seen.
pub(super) fn read(shell: &mut Shell, key: &ViewKey) {
    if *key == ViewKey::Releases && shell.open_tab() == Some(Tab::Changelog) {
        see(shell);
    }
}

pub(super) fn see(shell: &mut Shell) {
    shell.changelog.see(shell.tabs.changelog_shown());
}

pub(super) fn unseen(shell: &Shell) -> bool {
    shell.tabs.changelog_shown().unseen(&shell.changelog.seen)
}

pub(super) fn area(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.entity().downgrade();
    let on_side: OnSide = Rc::new(move |side, _, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            shell.tabs.changelog_pane().set_side(side);
            cx.notify();
        });
    });

    let header = ViewHeader {
        controls: changelog_view::controls(
            shell.tabs.changelog_shown(),
            &shell.launched.theme,
            &on_side,
        ),
        ..ViewHeader::default()
    };

    changelog_view::screen(
        shell.tabs.changelog_shown(),
        match shell.tabs.changelog_shown().side() {
            ChangelogSide::News => &shell.scrolls.panes.changelog_news,
            ChangelogSide::Technical => &shell.scrolls.panes.changelog_technical,
        },
        &shell.launched.theme,
        header_row::draw(shell, "changelog", header, 0.0, cx),
    )
}

pub(crate) fn notes() -> Vec<ChangelogNote> {
    ob_migrate::changelog::ENTRIES
        .iter()
        .filter_map(|(id, source)| {
            let entry = ob_migrate::changelog::parse(source).ok()?;

            Some(ChangelogNote {
                id: (*id).to_owned(),
                date: entry.date.to_string(),
                group: entry.extra.group.label().to_owned(),
                title: entry.title,
                summary: entry.description,
                breaking: entry.extra.breaking,
            })
        })
        .collect()
}

#[derive(Debug, Default)]
pub(crate) struct State {
    pub(crate) seen: ChangelogSeen,
    /// None keeps nothing on disk.
    file: Option<PathBuf>,
}

impl State {
    /// With nothing saved yet, everything in this build counts as seen, so a first run marks nothing. A stub window
    /// and a test never read or write the real file.
    pub(crate) fn load(root: &Path, keep: bool, pane: &ChangelogPane) -> Self {
        let file = keep.then(|| root.join(".overbridge").join("gui-changelog.json"));
        let saved = file.as_deref().and_then(|file| {
            ob_fs::read_json::<ChangelogSeen>(file).unwrap_or_else(|error| {
                log::warn!("changelog state not read: {error}");
                None
            })
        });
        let first = saved.is_none();
        let state = Self {
            seen: saved.unwrap_or_else(|| pane.seen(&ChangelogSeen::default())),
            file,
        };
        if first {
            state.save();
        }

        state
    }

    /// Records what the pane lists now as seen.
    pub(crate) fn see(&mut self, pane: &ChangelogPane) {
        let seen = pane.seen(&self.seen);
        if seen != self.seen {
            self.seen = seen;
            self.save();
        }
    }

    fn save(&self) {
        let Some(file) = &self.file else {
            return;
        };
        if let Err(error) = ob_fs::write_json(file, &self.seen) {
            log::warn!("changelog state not saved: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn pane(ids: &[&str]) -> ChangelogPane {
        let note = |id: &&str| ChangelogNote {
            id: (*id).to_owned(),
            date: "2026-01-01".to_owned(),
            group: "Added".to_owned(),
            title: (*id).to_owned(),
            summary: (*id).to_owned(),
            breaking: false,
        };

        ChangelogPane::new(ids.iter().map(note).collect())
    }

    #[test]
    fn a_first_run_marks_nothing_and_a_later_build_keeps_its_new_entry_unseen() {
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        let first = State::load(root.path(), true, &pane(&["a"]));
        let upgraded = pane(&["a", "b"]);
        let mut later = State::load(root.path(), true, &upgraded);
        let unseen = (
            pane(&["a"]).unseen(&first.seen),
            upgraded.unseen(&later.seen),
        );
        later.see(&upgraded);

        assert_eq!(unseen, (false, true));
        assert!(!upgraded.unseen(&State::load(root.path(), true, &upgraded).seen));
    }

    #[test]
    fn every_built_in_entry_parses() {
        assert_eq!(notes().len(), ob_migrate::changelog::ENTRIES.len());
    }
}
