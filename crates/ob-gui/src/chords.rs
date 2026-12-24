//! The Alt chords the window handles itself, and what each asks of it. Pure over the key event, so a chord is tested without a window.

use gpui::KeyDownEvent;

/// `?`, typed with no Ctrl, Alt or platform key, shows or hides the shortcuts sheet.
pub(crate) fn is_help(keystroke: &gpui::Keystroke) -> bool {
    let modifiers = &keystroke.modifiers;

    keystroke.key_char.as_deref() == Some("?")
        && !modifiers.control
        && !modifiers.alt
        && !modifiers.platform
}

/// Alt-Escape takes the keyboard back from a terminal pane to the workspace list.
pub(crate) fn is_leave(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "escape"
}

/// Alt-T hands the keyboard to the top pane and back.
pub(crate) fn is_toggle_top(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "t"
}

/// Alt-N hands the keyboard to the turns panel and back.
pub(crate) fn is_toggle_turns(event: &KeyDownEvent) -> bool {
    plain_alt(event) && event.keystroke.key == "n"
}

/// Alt-M shows or hides the review statistics.
pub(crate) fn is_toggle_perf(event: &KeyDownEvent) -> bool {
    plain_alt(event) && event.keystroke.key == "m"
}

/// Whether an agent runs this window: its decisions are the user's, so the pane refuses them.
pub(crate) fn under_agent() -> bool {
    std::env::var("CLAUDECODE").is_ok_and(|value| !value.is_empty())
}

/// Alt-D shows or hides the diff of the tab.
pub(crate) fn is_toggle_diff(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "d"
}

/// Alt-S switches the tab between the agent and the shell.
pub(crate) fn is_toggle_shell(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "s"
}

/// Alt-E opens the editor on the file named by `OB_GUI_EDIT`.
pub(crate) fn is_open_editor(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "e"
}

/// Alt-W opens the next workspace that waits on the user, as tmux's `next` does.
pub(crate) fn is_next_waiting(event: &KeyDownEvent) -> bool {
    plain_alt(event) && event.keystroke.key == "w"
}

/// Alt-X closes the focused tab.
pub(crate) fn is_close_tab(event: &KeyDownEvent) -> bool {
    plain_alt(event) && event.keystroke.key == "x"
}

/// Alt held with no Ctrl, Shift or platform key, so a wider chord reaches the terminal.
pub(crate) const fn plain_alt(event: &KeyDownEvent) -> bool {
    let modifiers = &event.keystroke.modifiers;
    modifiers.alt && !modifiers.control && !modifiers.shift && !modifiers.platform
}

/// Ctrl-Alt-C types the command that resumes the agent's session in the real `claude` TUI into the shell.
pub(crate) fn is_resume(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.modifiers.control && event.keystroke.key == "c"
}

/// Alt-I shows or hides the chat composer.
pub(crate) fn is_toggle_composer(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "i"
}

/// Alt-L shows or hides the work waiting for local review.
pub(crate) fn is_toggle_review(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "l"
}

/// Alt-P shows or hides the proposals.
pub(crate) fn is_toggle_proposals(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "p"
}

/// Alt-R shows or hides the requests that wait on the user.
pub(crate) fn is_toggle_requests(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "r"
}

fn moves(event: &KeyDownEvent) -> Option<TabMove> {
    tab_move(plain_alt(event), &event.keystroke.key)
}

fn is_next_tab(event: &KeyDownEvent) -> bool {
    moves(event) == Some(TabMove::Cycle(true))
}

fn is_previous_tab(event: &KeyDownEvent) -> bool {
    moves(event) == Some(TabMove::Cycle(false))
}

fn is_next_workspace(event: &KeyDownEvent) -> bool {
    moves(event) == Some(TabMove::Step(true))
}

fn is_previous_workspace(event: &KeyDownEvent) -> bool {
    moves(event) == Some(TabMove::Step(false))
}

fn is_numbered_workspace(event: &KeyDownEvent) -> bool {
    matches!(moves(event), Some(TabMove::Goto(_)))
}

/// One chord as the shortcuts sheet lists it.
pub(crate) struct Chord {
    pub(crate) key: &'static str,
    pub(crate) does: &'static str,
    pub(crate) matches: fn(&KeyDownEvent) -> bool,
}

const fn chord(key: &'static str, does: &'static str, matches: fn(&KeyDownEvent) -> bool) -> Chord {
    Chord { key, does, matches }
}

/// Every chord the window takes before a terminal does.
pub(crate) const CHORDS: [Chord; 19] = [
    chord("alt-w", "Next waiting workspace", is_next_waiting),
    chord("alt-]", "Next tab", is_next_tab),
    chord("alt-[", "Previous tab", is_previous_tab),
    chord("alt-.", "Next workspace", is_next_workspace),
    chord("alt-,", "Previous workspace", is_previous_workspace),
    chord(
        "alt-1",
        "Workspace by number, 1 to 9",
        is_numbered_workspace,
    ),
    chord("alt-x", "Close tab", is_close_tab),
    chord("alt-t", "Top pane", is_toggle_top),
    chord("alt-n", "Turns panel", is_toggle_turns),
    chord("alt-escape", "Back to the list", is_leave),
    chord("alt-s", "Agent or shell", is_toggle_shell),
    chord("alt-d", "Diff", is_toggle_diff),
    chord("alt-e", "Editor", is_open_editor),
    chord("ctrl-alt-c", "Resume in the shell", is_resume),
    chord("alt-i", "Chat composer", is_toggle_composer),
    chord("alt-l", "Local review", is_toggle_review),
    chord("alt-p", "Proposals", is_toggle_proposals),
    chord("alt-r", "Requests", is_toggle_requests),
    chord("alt-m", "Review statistics", is_toggle_perf),
];

/// A move between tabs or workspaces an Alt chord asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabMove {
    Cycle(bool),
    Step(bool),
    Goto(usize),
}

/// Alt-. and Alt-, move to the next and previous workspace and Alt-1 to Alt-9 to the workspace of that number, as the
/// tmux bindings do; Alt-] and Alt-[ cycle the opened tabs.
pub(crate) fn tab_move(alt: bool, key: &str) -> Option<TabMove> {
    if !alt {
        return None;
    }
    match key {
        "]" => Some(TabMove::Cycle(true)),
        "[" => Some(TabMove::Cycle(false)),
        "." => Some(TabMove::Step(true)),
        "," => Some(TabMove::Step(false)),
        digit => {
            let number = digit
                .parse::<usize>()
                .ok()
                .filter(|number| (1..=9).contains(number))?;
            Some(TabMove::Goto(number.saturating_sub(1)))
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use gpui::{KeyDownEvent, Keystroke};

    use super::{CHORDS, TabMove, is_help, tab_move};

    #[test]
    fn each_listed_chord_is_taken_by_its_own_predicate_alone() {
        for listed in &CHORDS {
            let event = KeyDownEvent {
                keystroke: Keystroke::parse(listed.key).expect("parses"),
                is_held: false,
                prefer_character_input: false,
            };
            let taken: Vec<_> = CHORDS
                .iter()
                .filter(|other| (other.matches)(&event))
                .map(|other| other.does)
                .collect();

            assert_eq!(taken, [listed.does], "{}", listed.key);
        }
    }

    #[test]
    fn a_typed_question_mark_asks_for_help_unless_ctrl_alt_or_super_is_held() {
        let cases = [
            ("shift-/->?", true),
            ("?->?", true),
            ("/->/", false),
            ("ctrl-shift-/->?", false),
            ("alt-shift-/->?", false),
        ];

        for (press, expect) in cases {
            let keystroke = Keystroke::parse(press).expect("parses");

            assert_eq!(is_help(&keystroke), expect, "{press}");
        }
    }

    #[test]
    fn alt_chords_move_between_tabs_and_workspaces() {
        let cases = [
            (true, "]", Some(TabMove::Cycle(true))),
            (true, ".", Some(TabMove::Step(true))),
            (true, "[", Some(TabMove::Cycle(false))),
            (true, ",", Some(TabMove::Step(false))),
            (true, "1", Some(TabMove::Goto(0))),
            (true, "9", Some(TabMove::Goto(8))),
            (true, "0", None),
            (true, "x", None),
            (false, "1", None),
            (false, "]", None),
        ];
        for (alt, key, expect) in cases {
            assert_eq!(tab_move(alt, key), expect, "{key}");
        }
    }
}
