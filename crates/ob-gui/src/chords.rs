//! The Alt chords the window handles itself, and what each asks of it. Pure over the key event, so a chord is tested without a window.

use gpui::KeyDownEvent;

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

    use super::{TabMove, tab_move};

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
