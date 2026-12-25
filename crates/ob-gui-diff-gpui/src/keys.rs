//! Keys of the diff pane and what each does to the state. Pure: the pane maps a GPUI key to `ob_gui_api::Key`.

use ob_action::Scope;
use ob_diffview::Mode;
use ob_gui_api::{Key, Modifiers};
use ob_gui_diff::{DiffState, Move, PatchAction};

/// What a key asks of the diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Cursor one row down.
    Down,
    /// Cursor one row up.
    Up,
    /// Cursor one page down.
    PageDown,
    /// Cursor one page up.
    PageUp,
    /// Cursor to the first row.
    Top,
    /// Cursor to the last row.
    Bottom,
    /// Next hunk header.
    NextHunk,
    /// Previous hunk header.
    PrevHunk,
    /// Next file header.
    NextFile,
    /// Previous file header.
    PrevFile,
    /// Fold or unfold the hunk under the cursor.
    ToggleFold,
    /// Fold every hunk.
    FoldAll,
    /// Unfold every hunk.
    ExpandAll,
    /// Switch between split and inline.
    ToggleMode,
    /// Switch between the focused view and everything.
    ToggleEverything,
    /// Switch the focused view between context and relaxed context.
    ToggleRelaxed,
    /// Start or end a selection.
    Select,
    /// Copy the selection.
    Copy,
    /// Stage, unstage or revert the hunk under the cursor.
    Patch(PatchAction),
    /// Open the file under the cursor in the editor, at its line.
    Edit,
    /// Turn follow mode on or off.
    Follow,
    /// Compare the next scope.
    SwitchScope,
    /// Show the turn before the one shown.
    OlderTurn,
    /// Show the turn after the one shown.
    NewerTurn,
    /// Open the file list.
    Files,
    OpenHidden,
}

/// What the shell has to do after a command: the pane runs nothing itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Only the view changed.
    None,
    /// Put this text on the clipboard.
    Copy(String),
    /// Pipe `patch` to the `git apply` of `action`, then reload the diff.
    Patch {
        /// What to do with the hunk.
        action: PatchAction,
        /// The one-hunk patch.
        patch: String,
    },
    /// Read the diff of this scope and show it.
    Scope(Scope),
    /// Read the diff of the turn that began at this time and show it.
    Turn(u64),
    /// Follow mode was turned on or off: the shell starts or stops reloading the diff.
    Follow,
    /// Open the diff's file number `file` in the editor at `line`, the cursor's.
    Edit {
        /// The file's index in the diff.
        file: usize,
        /// The line to open at; none on a file header.
        line: Option<usize>,
    },
}

/// The scopes the pane switches between, in the order it shows them.
pub const SCOPES: [Scope; 3] = [Scope::Branch, Scope::Uncommitted, Scope::Turn];

/// What the switch calls `scope`.
#[must_use]
pub const fn scope_label(scope: Scope) -> &'static str {
    match scope {
        Scope::Branch => "Branch",
        Scope::Uncommitted => "Uncommitted",
        Scope::Committed => "Committed",
        Scope::Turn => "Last turn",
    }
}

/// The scope after `scope`, round [`SCOPES`].
#[must_use]
pub const fn next_scope(scope: Scope) -> Scope {
    match scope {
        Scope::Branch => Scope::Uncommitted,
        Scope::Uncommitted => Scope::Turn,
        Scope::Committed | Scope::Turn => Scope::Branch,
    }
}

/// The command of a key, if it is one of the pane's. Revert needs shift, since it loses work.
#[must_use]
pub fn command(key: &Key) -> Option<Command> {
    let shift = key.modifiers.contains(Modifiers::SHIFT);
    let ctrl = key.modifiers.contains(Modifiers::CTRL);
    if key.modifiers.contains(Modifiers::ALT) || key.modifiers.contains(Modifiers::SUPER) {
        return None;
    }
    Some(match (key.name.as_str(), ctrl, shift) {
        ("j" | "down", false, false) => Command::Down,
        ("k" | "up", false, false) => Command::Up,
        ("d", true, false) | ("pagedown", false, false) => Command::PageDown,
        ("u", true, false) | ("pageup", false, false) => Command::PageUp,
        ("g" | "home", false, false) => Command::Top,
        ("g", false, true) | ("end", false, false) => Command::Bottom,
        ("n", false, false) => Command::NextHunk,
        ("n", false, true) => Command::PrevHunk,
        ("]", false, false) => Command::NextFile,
        ("[", false, false) => Command::PrevFile,
        ("z", false, false) => Command::ToggleFold,
        ("z", false, true) => Command::FoldAll,
        ("e", false, false) => Command::ExpandAll,
        ("m", false, false) => Command::ToggleMode,
        ("a", false, false) => Command::ToggleEverything,
        ("c", false, false) => Command::ToggleRelaxed,
        ("v", false, false) => Command::Select,
        ("y", false, false) => Command::Copy,
        ("o", false, false) => Command::Edit,
        ("f", false, false) => Command::Follow,
        ("t", false, false) => Command::SwitchScope,
        ("l", false, false) => Command::Files,
        ("enter", false, false) => Command::OpenHidden,
        // a shifted bracket arrives as itself with shift, or as the brace it types
        ("[", false, true) | ("{", false, _) => Command::OlderTurn,
        ("]", false, true) | ("}", false, _) => Command::NewerTurn,
        ("s", false, false) => Command::Patch(PatchAction::Stage),
        ("u", false, false) => Command::Patch(PatchAction::Unstage),
        ("r", false, true) => Command::Patch(PatchAction::Revert),
        _ => return None,
    })
}

/// Runs a command on the state for a window of `height` rows.
pub fn apply(state: &mut DiffState, command: Command, height: usize) -> Effect {
    match command {
        Command::Down => state.move_cursor(Move::Down(1), height),
        Command::Up => state.move_cursor(Move::Up(1), height),
        Command::PageDown => state.page(Move::Down(1), height),
        Command::PageUp => state.page(Move::Up(1), height),
        Command::Top => state.move_cursor(Move::Up(usize::MAX), height),
        Command::Bottom => state.move_cursor(Move::Down(usize::MAX), height),
        Command::NextHunk => {
            state.next_hunk(height);
        }
        Command::PrevHunk => {
            state.prev_hunk(height);
        }
        Command::NextFile => {
            state.next_file(height);
        }
        Command::PrevFile => {
            state.prev_file(height);
        }
        Command::ToggleFold => state.toggle_fold(height),
        Command::FoldAll => state.fold_all(height),
        Command::ExpandAll => state.expand_all(height),
        Command::ToggleMode => {
            let other = match state.mode() {
                Mode::Split => Mode::Inline,
                Mode::Inline => Mode::Split,
            };
            state.set_mode(other, height);
        }
        Command::ToggleEverything => state.toggle_everything(height),
        Command::OpenHidden => {
            state.toggle_hidden(height);
        }
        Command::ToggleRelaxed => state.toggle_relaxed(height),
        Command::Select => state.toggle_selection(),
        // the pane holds the scope, the turn and the file list, so it answers these itself
        Command::SwitchScope | Command::OlderTurn | Command::NewerTurn | Command::Files => {}
        Command::Copy => {
            let text = state.selected_text();
            return if text.is_empty() {
                Effect::None
            } else {
                Effect::Copy(text)
            };
        }
        Command::Follow => return Effect::Follow,
        Command::Edit => {
            return state
                .cursor_target()
                .map_or(Effect::None, |(file, line)| Effect::Edit { file, line });
        }
        Command::Patch(action) => {
            return state
                .cursor_hunk_patch()
                .map_or(Effect::None, |patch| Effect::Patch { action, patch });
        }
    }
    Effect::None
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    const DIFF: &str = "diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,4 +1,4 @@
 one
-let two = 2;
+let three = 2;
 four
@@ -20,2 +20,2 @@
-x
+y
 z
";

    fn press(name: &str, modifiers: Modifiers) -> Option<Command> {
        command(&Key {
            name: name.to_owned(),
            modifiers,
        })
    }

    fn state() -> DiffState {
        DiffState::new(parse_diff(DIFF).unwrap_or_default(), Mode::Split)
    }

    #[test]
    fn keys_map_to_commands_and_revert_needs_shift() {
        let none = Modifiers::NONE;
        let cases = [
            (press("j", none), Some(Command::Down)),
            (press("o", none), Some(Command::Edit)),
            (press("down", none), Some(Command::Down)),
            (press("d", Modifiers::CTRL), Some(Command::PageDown)),
            (press("u", none), Some(Command::Patch(PatchAction::Unstage))),
            (press("u", Modifiers::CTRL), Some(Command::PageUp)),
            (press("r", none), None),
            (
                press("r", Modifiers::SHIFT),
                Some(Command::Patch(PatchAction::Revert)),
            ),
            (press("n", Modifiers::SHIFT), Some(Command::PrevHunk)),
            (press("j", Modifiers::ALT), None),
            (press("q", none), None),
        ];
        for (got, want) in cases {
            assert_eq!(got, want);
        }
    }

    #[test]
    fn commands_move_fold_switch_mode_and_copy() {
        let mut diff = state();
        assert_eq!(apply(&mut diff, Command::NextHunk, 20), Effect::None);
        let hunk_row = diff.cursor();
        apply(&mut diff, Command::ToggleMode, 20);
        let inline = diff.mode();
        apply(&mut diff, Command::Bottom, 20);
        let bottom = diff.cursor();
        apply(&mut diff, Command::Top, 20);
        assert_eq!(
            (hunk_row, inline, bottom > hunk_row, diff.cursor()),
            (1, Mode::Inline, true, 0)
        );
        apply(&mut diff, Command::Down, 20);
        assert_eq!(
            apply(&mut diff, Command::Copy, 20),
            Effect::Copy("@@ -1,4 +1,4 @@\n".to_owned())
        );
    }

    #[test]
    fn edit_names_the_file_and_the_line_under_the_cursor() {
        let mut diff = state();
        assert_eq!(
            apply(&mut diff, Command::Edit, 20),
            Effect::Edit {
                file: 0,
                line: None
            }
        );
        apply(&mut diff, Command::Down, 20);
        apply(&mut diff, Command::Down, 20);
        apply(&mut diff, Command::Down, 20);
        assert_eq!(
            apply(&mut diff, Command::Edit, 20),
            Effect::Edit {
                file: 0,
                line: Some(2)
            }
        );
    }

    #[test]
    fn a_patch_command_hands_the_hunk_to_the_shell_and_does_nothing_on_a_file_header() {
        let mut diff = state();
        assert_eq!(
            apply(&mut diff, Command::Patch(PatchAction::Stage), 20),
            Effect::None
        );
        apply(&mut diff, Command::NextHunk, 20);
        let Effect::Patch { action, patch } =
            apply(&mut diff, Command::Patch(PatchAction::Stage), 20)
        else {
            panic!("no patch on a hunk header");
        };
        assert_eq!(action, PatchAction::Stage);
        assert!(patch.contains("@@ -1,4 +1,4 @@") && patch.contains("+let three = 2;"));
    }

    #[test]
    fn every_scope_has_a_next_one_listed_or_not() {
        assert_eq!(
            [
                Scope::Branch,
                Scope::Uncommitted,
                Scope::Turn,
                Scope::Committed
            ]
            .map(next_scope),
            [
                Scope::Uncommitted,
                Scope::Turn,
                Scope::Branch,
                Scope::Branch
            ]
        );
    }
}
