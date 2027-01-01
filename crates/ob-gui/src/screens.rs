//! One row per title bar screen, in bar order. A new screen is a variant and a row here.

use gpui::Keystroke;

use crate::tabs::Tab;
use ob_gui_api::control_ids::{
    ControlId, SCREEN_ARMADA, SCREEN_AUDIT, SCREEN_FINISHED, SCREEN_FLEET, SCREEN_ORCHESTRATOR,
    SCREEN_PERF, SCREEN_PRS, SCREEN_REPOS, SCREEN_REVIEWS, SCREEN_RUNNING, SCREEN_WORK,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Orchestrator,
    Fleet,
    Reviews,
    Prs,
    Work,
    Repos,
    Running,
    Checks,
    Finished,
    Perf,
    Audit,
    Armada,
}

impl Screen {
    pub(crate) const fn control(self) -> ControlId {
        match self {
            Self::Orchestrator => SCREEN_ORCHESTRATOR,
            Self::Fleet => SCREEN_FLEET,
            Self::Reviews => SCREEN_REVIEWS,
            Self::Prs => SCREEN_PRS,
            Self::Work => SCREEN_WORK,
            Self::Repos => SCREEN_REPOS,
            Self::Running => SCREEN_RUNNING,
            Self::Finished => SCREEN_FINISHED,
            Self::Checks | Self::Perf => SCREEN_PERF,
            Self::Audit => SCREEN_AUDIT,
            Self::Armada => SCREEN_ARMADA,
        }
    }

    /// What a click record calls the screen.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Orchestrator => "orchestrator",
            Self::Fleet => "fleet",
            Self::Reviews => "reviews",
            Self::Prs => "prs",
            Self::Work => "work",
            Self::Repos => "repos",
            Self::Running => "running",
            Self::Checks => "checks",
            Self::Finished => "finished",
            Self::Perf => "perf",
            Self::Audit => "audit",
            Self::Armada => "armada",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) screen: Screen,
    pub(crate) label: &'static str,
    /// As the keymap writes it.
    pub(crate) key: &'static str,
    /// None for the main view.
    pub(crate) tab: Option<Tab>,
}

pub(crate) const SCREENS: [Row; 11] = [
    Row {
        screen: Screen::Orchestrator,
        label: "Orchestrator",
        key: "f1",
        tab: Some(Tab::Orchestrator),
    },
    Row {
        screen: Screen::Fleet,
        label: "Fleet",
        key: "f2",
        tab: None,
    },
    Row {
        screen: Screen::Reviews,
        label: "Reviews",
        key: "f3",
        tab: Some(Tab::Prs),
    },
    Row {
        screen: Screen::Prs,
        label: "PRs",
        key: "f12",
        tab: Some(Tab::Mine),
    },
    Row {
        screen: Screen::Work,
        label: "Work",
        key: "f4",
        tab: Some(Tab::Work),
    },
    Row {
        screen: Screen::Repos,
        label: "Repos",
        key: "f5",
        tab: Some(Tab::Repos),
    },
    Row {
        screen: Screen::Running,
        label: "Running",
        key: "f6",
        tab: Some(Tab::Running),
    },
    Row {
        screen: Screen::Finished,
        label: "Finished",
        key: "f8",
        tab: Some(Tab::Finished),
    },
    Row {
        screen: Screen::Perf,
        label: "Perf",
        key: "f9",
        tab: Some(Tab::Perf),
    },
    Row {
        screen: Screen::Audit,
        label: "Audit",
        key: "f10",
        tab: Some(Tab::Audit),
    },
    Row {
        screen: Screen::Armada,
        label: "Armada",
        key: "f11",
        tab: Some(Tab::Armada),
    },
];

/// What the palette, IPC and scenarios call the Checks view.
pub(crate) const CHECKS_NAME: &str = "@checks";

/// Checks is no screen of its own: its key opens Perf at that view.
pub(crate) const CHECKS: Row = Row {
    screen: Screen::Checks,
    label: "Checks",
    key: "f7",
    tab: Some(Tab::Perf),
};

/// Every screen key in the order shown, Checks before Finished.
pub(crate) fn keyed() -> impl Iterator<Item = &'static Row> {
    let before = |row: &&Row| row.screen != Screen::Finished;

    SCREENS
        .iter()
        .take_while(before)
        .chain([&CHECKS])
        .chain(SCREENS.iter().skip_while(before))
}

pub(crate) fn key_label(key: &str) -> String {
    key.split('-')
        .map(|part| {
            let mut letters = part.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// Unmodified function keys only. Alt-R is a pane chord, which toggles, so it is not one of these.
pub(crate) fn of_key(keystroke: &Keystroke) -> Option<&'static Row> {
    if keystroke.modifiers.modified() {
        return None;
    }

    keyed().find(|row| row.key.starts_with('f') && row.key == keystroke.key)
}

/// `open` is the orchestration tab over the pane; with none, a `review` workspace's pane belongs to Reviews.
pub(crate) fn active(open: Option<Tab>, review: bool) -> usize {
    let main = if review {
        Screen::Reviews
    } else {
        Screen::Fleet
    };

    open.and_then(|tab| SCREENS.iter().position(|row| row.tab == Some(tab)))
        .or_else(|| SCREENS.iter().position(|row| row.screen == main))
        .unwrap_or_default()
}

pub(crate) fn shown(open: Option<Tab>, review: bool) -> Screen {
    SCREENS
        .get(active(open, review))
        .map_or(Screen::Fleet, |row| row.screen)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_bar_lists_the_screens_in_artboard_order_with_their_keys() {
        let bar: Vec<_> = SCREENS
            .iter()
            .map(|row| (row.label, key_label(row.key)))
            .collect();

        assert_eq!(
            bar,
            [
                ("Orchestrator", "F1".to_owned()),
                ("Fleet", "F2".to_owned()),
                ("Reviews", "F3".to_owned()),
                ("PRs", "F12".to_owned()),
                ("Work", "F4".to_owned()),
                ("Repos", "F5".to_owned()),
                ("Running", "F6".to_owned()),
                ("Finished", "F8".to_owned()),
                ("Perf", "F9".to_owned()),
                ("Audit", "F10".to_owned()),
                ("Armada", "F11".to_owned()),
            ]
        );
    }

    #[test]
    fn only_a_bare_bound_function_key_opens_a_screen() {
        let cases = [
            ("f2", Some(Screen::Fleet)),
            ("f3", Some(Screen::Reviews)),
            ("f12", Some(Screen::Prs)),
            ("f4", Some(Screen::Work)),
            ("f9", Some(Screen::Perf)),
            ("f10", Some(Screen::Audit)),
            ("f11", Some(Screen::Armada)),
            ("f7", Some(Screen::Checks)),
            ("f8", Some(Screen::Finished)),
            ("f1", Some(Screen::Orchestrator)),
            ("f5", Some(Screen::Repos)),
            ("f6", Some(Screen::Running)),
            ("shift-f4", None),
            ("alt-f4", None),
            ("ctrl-f2", None),
            ("alt-r", None),
        ];

        for (key, expect) in cases {
            let keystroke = Keystroke::parse(key).expect("parses");

            assert_eq!(of_key(&keystroke).map(|row| row.screen), expect, "{key}");
        }
    }

    #[test]
    fn the_active_screen_follows_the_tab_over_the_pane() {
        let cases = [
            (Some(Tab::Orchestrator), false, 0),
            (None, false, 1),
            (None, true, 2),
            (Some(Tab::Prs), false, 2),
            (Some(Tab::Mine), false, 3),
            (Some(Tab::Work), true, 4),
            (Some(Tab::Repos), false, 5),
            (Some(Tab::Running), false, 6),
            (Some(Tab::Finished), false, 7),
            (Some(Tab::Perf), false, 8),
            (Some(Tab::Audit), false, 9),
            (Some(Tab::Armada), false, 10),
        ];

        for (open, review, expect) in cases {
            assert_eq!(active(open, review), expect, "{open:?} {review}");
        }
    }
}
