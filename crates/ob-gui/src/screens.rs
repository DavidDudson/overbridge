//! One row per title bar screen, in bar order. A new screen is a variant and a row here.

use gpui::Keystroke;

use crate::tabs::Tab;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Orchestrator,
    Fleet,
    Reviews,
    Work,
    Running,
    Checks,
    Perf,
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

pub(crate) const SCREENS: [Row; 7] = [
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
        screen: Screen::Work,
        label: "Work",
        key: "f4",
        tab: Some(Tab::Work),
    },
    Row {
        screen: Screen::Running,
        label: "Running",
        key: "f6",
        tab: Some(Tab::Running),
    },
    Row {
        screen: Screen::Checks,
        label: "Checks",
        key: "f7",
        tab: Some(Tab::Checks),
    },
    Row {
        screen: Screen::Perf,
        label: "Perf",
        key: "f9",
        tab: Some(Tab::Perf),
    },
];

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

    SCREENS
        .iter()
        .find(|row| row.key.starts_with('f') && row.key == keystroke.key)
}

/// `open` is the orchestration tab over the pane.
pub(crate) fn active(open: Option<Tab>) -> usize {
    SCREENS
        .iter()
        .position(|row| row.tab == open)
        .or_else(|| SCREENS.iter().position(|row| row.screen == Screen::Fleet))
        .unwrap_or_default()
}

pub(crate) fn shown(open: Option<Tab>) -> Screen {
    SCREENS
        .get(active(open))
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
                ("Work", "F4".to_owned()),
                ("Running", "F6".to_owned()),
                ("Checks", "F7".to_owned()),
                ("Perf", "F9".to_owned()),
            ]
        );
    }

    #[test]
    fn only_a_bare_bound_function_key_opens_a_screen() {
        let cases = [
            ("f2", Some(Screen::Fleet)),
            ("f3", Some(Screen::Reviews)),
            ("f4", Some(Screen::Work)),
            ("f9", Some(Screen::Perf)),
            ("f7", Some(Screen::Checks)),
            ("f1", Some(Screen::Orchestrator)),
            ("f5", None),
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
            (Some(Tab::Orchestrator), 0),
            (None, 1),
            (Some(Tab::Prs), 2),
            (Some(Tab::Work), 3),
            (Some(Tab::Running), 4),
            (Some(Tab::Requests), 1),
            (Some(Tab::Checks), 5),
            (Some(Tab::Perf), 6),
        ];

        for (open, expect) in cases {
            assert_eq!(active(open), expect, "{open:?}");
        }
    }
}
