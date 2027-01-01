//! Pure: the pane maps a GPUI key to `ob_gui_api::Key`.

use std::collections::BTreeSet;

use ob_action::Scope;
use ob_diffview::{Mode, Seen};
use ob_gui_api::{Key, Modifiers};
use ob_gui_diff::{DiffState, Highlight, Move, PatchAction, Side, Signatures};

/// Where a file of the diff is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenIn {
    /// The terminal editor in the window.
    Editor,
    Ide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Show this layout; `ToggleMode` cycles them.
    Layout(Mode),
    Down,
    Up,
    PageDown,
    PageUp,
    Top,
    Bottom,
    NextHunk,
    PrevHunk,
    NextFile,
    PrevFile,
    ToggleFold,
    FoldAll,
    ExpandAll,
    ToggleMode,
    ToggleEverything,
    ToggleRelaxed,
    /// Marks the hunk or file at the cursor viewed, or unmarks it.
    Viewed,
    /// Leaves the viewed hunks out, or folds them back in.
    SinceView,
    Select,
    Copy,
    Patch(PatchAction),
    Edit,
    Follow,
    SwitchScope,
    OlderTurn,
    NewerTurn,
    OlderEdit,
    NewerEdit,
    Files,
    OpenHidden,
    Threads,
    ItemNames,
    /// Leave out, or bring back, the changes an agent judged routine.
    ToggleMatters,
    Signatures(Signatures),
    Highlight(Highlight),
    Reply,
    ResolveThread,
    FullDiff,
    Comment(Side),
    RemoveComment,
    DropOutdated,
    Send,
    /// Read the diff again, for a change no event announced.
    Reload,
}

impl Command {
    pub(crate) const fn needs_worktree(self) -> bool {
        matches!(
            self,
            Self::Patch(_)
                | Self::Edit
                | Self::Follow
                | Self::SwitchScope
                | Self::OlderTurn
                | Self::NewerTurn
                | Self::OlderEdit
                | Self::NewerEdit
                | Self::Comment(_)
                | Self::RemoveComment
                | Self::DropOutdated
                | Self::Send
                | Self::Reload
        )
    }
}

/// What submitting a pending review says about the change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Comment,
    Approve,
    RequestChanges,
}

/// The shell carries it out; the pane runs nothing itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    Copy(String),
    /// Pipe `patch` to the `git apply` of `action`, then reload the diff.
    Patch {
        action: PatchAction,
        patch: String,
    },
    Scope(Scope),
    /// The comments on the diff: the line to type, and what `send --notes` takes.
    Send {
        text: String,
        notes: String,
    },
    /// The turn that began at this time.
    Turn(u64),
    /// The shell starts or stops reloading the diff.
    Follow,
    FullDiff,
    /// The shell reads the diff again.
    Reload,
    /// The user picked this layout; the shell keeps it and fits every pane to it.
    Layout(Mode),
    ThreadReply {
        thread: String,
        about: String,
        body: String,
    },
    ThreadResolve {
        thread: String,
        about: String,
    },
    /// Keep a comment in the pending review of `about`, a PR; `id` edits one.
    PendingSave {
        about: String,
        path: String,
        line: u64,
        start: Option<u64>,
        start_left: bool,
        left: bool,
        id: Option<String>,
        body: String,
    },
    PendingDiscard {
        about: String,
        id: String,
    },
    /// Submit the pending review of `about` with its `count` comments.
    PendingSubmit {
        about: String,
        event: Event,
        count: usize,
    },
    Edit {
        file: usize,
        /// None on a file header.
        line: Option<usize>,
        target: OpenIn,
    },
    /// The shell keeps these marks of `review`.
    Viewed {
        review: String,
        seen: BTreeSet<Seen>,
    },
}

/// In display order.
pub const SCOPES: [Scope; 3] = [Scope::Branch, Scope::Uncommitted, Scope::Turn];

#[must_use]
pub const fn scope_label(scope: Scope) -> &'static str {
    match scope {
        Scope::Branch => "Branch",
        Scope::Uncommitted => "Uncommitted",
        Scope::Committed => "Committed",
        Scope::Turn => "Last turn",
        Scope::Commits => "Commits",
    }
}

#[must_use]
pub const fn next_scope(scope: Scope) -> Scope {
    match scope {
        Scope::Branch => Scope::Uncommitted,
        Scope::Uncommitted => Scope::Turn,
        Scope::Committed | Scope::Turn | Scope::Commits => Scope::Branch,
    }
}

/// Revert needs shift, since it loses work.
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
        ("v", false, true) => Command::Viewed,
        ("l", false, true) => Command::SinceView,
        ("y", false, false) => Command::Copy,
        ("o", false, false) => Command::Edit,
        ("f", false, false) => Command::Follow,
        ("t", false, false) => Command::SwitchScope,
        (",", false, false) => Command::OlderEdit,
        (".", false, false) => Command::NewerEdit,
        ("l", false, false) => Command::Files,
        ("d", false, true) => Command::FullDiff,
        ("enter", false, false) => Command::OpenHidden,
        ("h", false, false) => Command::Threads,
        ("p", false, false) => Command::ItemNames,
        ("r", false, false) => Command::Reply,
        ("s", false, true) => Command::ResolveThread,
        ("enter", true, false) => Command::Send,
        ("i", false, false) => Command::Comment(Side::New),
        ("i", false, true) => Command::Comment(Side::Old),
        ("x", false, false) => Command::RemoveComment,
        ("x", false, true) => Command::DropOutdated,
        // a shifted bracket arrives as itself with shift, or as the brace it types
        ("[", false, true) | ("{", false, _) => Command::OlderTurn,
        ("]", false, true) | ("}", false, _) => Command::NewerTurn,
        ("s", false, false) => Command::Patch(PatchAction::Stage),
        ("u", false, false) => Command::Patch(PatchAction::Unstage),
        ("r", false, true) => Command::Patch(PatchAction::Revert),
        _ => return None,
    })
}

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
                Mode::Inline => Mode::Words,
                Mode::Words => Mode::Split,
            };
            state.set_mode(other, height);
            return Effect::Layout(other);
        }
        Command::Layout(mode) => {
            state.set_mode(mode, height);
            return Effect::Layout(mode);
        }
        Command::ToggleEverything => state.toggle_everything(height),
        Command::ToggleMatters => state.toggle_matters(height),
        Command::OpenHidden => {
            if !state.toggle_thread(height) && !state.goto_item(height) && !state.open_gap(height) {
                state.toggle_hidden(height);
            }
        }
        Command::Threads => state.toggle_threads(height),
        Command::ItemNames => state.toggle_item_names(height),
        Command::Signatures(signatures) => state.set_signatures(signatures, height),
        Command::Highlight(highlight) => state.set_highlight(highlight, height),
        Command::ToggleRelaxed => state.toggle_relaxed(height),
        Command::Select => state.toggle_selection(),
        Command::Viewed => {
            return state
                .toggle_viewed(height)
                .map_or(Effect::None, |(review, seen)| Effect::Viewed {
                    review,
                    seen,
                });
        }
        Command::SinceView => state.toggle_since_view(height),
        // the pane holds the scope, turn and file list, so it answers these itself
        Command::SwitchScope
        | Command::OlderTurn
        | Command::NewerTurn
        | Command::OlderEdit
        | Command::NewerEdit
        | Command::Files
        | Command::Comment(_)
        | Command::Reply
        | Command::ResolveThread
        | Command::Send => {}
        Command::RemoveComment => {
            state.remove_comment();
        }
        Command::DropOutdated => state.drop_outdated_comments(),
        Command::Copy => {
            let text = state.selected_text();
            return if text.is_empty() {
                Effect::None
            } else {
                Effect::Copy(text)
            };
        }
        Command::Follow => return Effect::Follow,
        Command::FullDiff => return Effect::FullDiff,
        Command::Reload => return Effect::Reload,
        Command::Edit => {
            return state
                .cursor_target()
                .map_or(Effect::None, |(file, line)| Effect::Edit {
                    file,
                    line,
                    target: OpenIn::Editor,
                });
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
            (press("r", none), Some(Command::Reply)),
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
        apply(&mut diff, Command::ToggleMode, 20);
        let words = diff.mode();
        apply(&mut diff, Command::Bottom, 20);
        let bottom = diff.cursor();
        apply(&mut diff, Command::Top, 20);
        assert_eq!(
            (hunk_row, inline, words, bottom > hunk_row, diff.cursor()),
            (1, Mode::Inline, Mode::Words, true, 0)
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
                line: None,
                target: OpenIn::Editor,
            }
        );
        apply(&mut diff, Command::Down, 20);
        apply(&mut diff, Command::Down, 20);
        apply(&mut diff, Command::Down, 20);
        assert_eq!(
            apply(&mut diff, Command::Edit, 20),
            Effect::Edit {
                file: 0,
                line: Some(2),
                target: OpenIn::Editor,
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
