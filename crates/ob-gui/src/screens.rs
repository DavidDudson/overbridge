//! The screens the title bar switches between: one row each, in bar order. A new screen is a variant and a row here.

use gpui::Keystroke;

use crate::tabs::Tab;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Fleet,
    Reviews,
    Work,
    Requests,
    Perf,
}

/// What the bar, the keys and the shortcuts sheet know of one screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) screen: Screen,
    pub(crate) label: &'static str,
    /// The key that opens it, as the keymap writes it.
    pub(crate) key: &'static str,
    /// The orchestration tab drawn for it; none for the main view.
    pub(crate) tab: Option<Tab>,
}

pub(crate) const SCREENS: [Row; 5] = [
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
        screen: Screen::Requests,
        label: "Requests",
        key: "alt-r",
        tab: Some(Tab::Requests),
    },
    Row {
        screen: Screen::Perf,
        label: "Perf",
        key: "f9",
        tab: Some(Tab::Perf),
    },
];

/// `key` as a tab or the sheet shows it.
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

/// The screen an unmodified function key opens. Alt-R is a pane chord, which toggles, so it is not one of these.
pub(crate) fn of_key(keystroke: &Keystroke) -> Option<&'static Row> {
    if keystroke.modifiers.modified() {
        return None;
    }

    SCREENS
        .iter()
        .find(|row| row.key.starts_with('f') && row.key == keystroke.key)
}

/// The place in the bar of the screen showing `open`, the orchestration tab over the pane.
pub(crate) fn active(open: Option<Tab>) -> usize {
    SCREENS
        .iter()
        .position(|row| row.tab == open)
        .unwrap_or_default()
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
                ("Fleet", "F2".to_owned()),
                ("Reviews", "F3".to_owned()),
                ("Work", "F4".to_owned()),
                ("Requests", "Alt-R".to_owned()),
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
            ("f1", None),
            ("f5", None),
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
            (None, 0),
            (Some(Tab::Prs), 1),
            (Some(Tab::Work), 2),
            (Some(Tab::Requests), 3),
            (Some(Tab::Perf), 4),
        ];

        for (open, expect) in cases {
            assert_eq!(active(open), expect, "{open:?}");
        }
    }
}
