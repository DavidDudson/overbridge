//! What the focused view draws: the files and lines the noise analysis leaves to read, with context around them.

use ob_diff::{FileDiff, Hunk, LineKind};
use ob_diffview::{HunkId, Shown};
use ob_proto::gui::{FileNote, HunkNote};

/// What the analysis says of one file, with its repo's context settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFocus {
    pub note: FileNote,
    /// Unchanged lines kept on each side of a change.
    pub context: u32,
    /// The same once the context is relaxed.
    pub relaxed_context: u32,
}

/// What of each file the focused view draws.
#[must_use]
pub(crate) fn shown(files: &[FileDiff], focus: &[Option<FileFocus>], relaxed: bool) -> Vec<Shown> {
    files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let Some(Some(focus)) = focus.get(index) else {
                return Shown::All;
            };
            if focus.note.hidden {
                return Shown::Hidden;
            }
            let context = if relaxed {
                focus.relaxed_context
            } else {
                focus.context
            };
            let context = usize::try_from(context).unwrap_or(usize::MAX);
            Shown::Lines(
                file.hunks
                    .iter()
                    .enumerate()
                    .map(|(at, hunk)| hunk_lines(hunk, focus.note.hunks.get(at), context))
                    .collect(),
            )
        })
        .collect()
}

/// Whether the analysis hides a changed line of the hunk.
#[must_use]
pub(crate) fn hides_change(files: &[FileDiff], focus: &[Option<FileFocus>], id: HunkId) -> bool {
    let hunk = files.get(id.file).and_then(|file| file.hunks.get(id.hunk));
    let note = focus
        .get(id.file)
        .and_then(Option::as_ref)
        .and_then(|focus| focus.note.hunks.get(id.hunk));
    hunk.is_some_and(|hunk| noise(hunk, note).contains(&true))
}

/// Whether each line is in a change block the analysis hides. A block is a run of changed lines between context lines.
fn noise(hunk: &Hunk, note: Option<&HunkNote>) -> Vec<bool> {
    let (mut block, mut inside) = (0_usize, false);
    hunk.lines
        .iter()
        .map(|line| {
            if line.kind == LineKind::Context {
                if inside {
                    block = block.saturating_add(1);
                }
                inside = false;
                return false;
            }
            inside = true;
            note.and_then(|note| note.blocks.get(block))
                .is_some_and(|block| block.reason.is_some())
        })
        .collect()
}

/// The changed lines left to read and `context` unchanged lines on each side of them.
fn hunk_lines(hunk: &Hunk, note: Option<&HunkNote>, context: usize) -> Vec<bool> {
    let noise = noise(hunk, note);
    let mut shown: Vec<bool> = hunk
        .lines
        .iter()
        .zip(&noise)
        .map(|(line, noise)| line.kind != LineKind::Context && !noise)
        .collect();
    near(hunk, &noise, context, 0..hunk.lines.len(), &mut shown);
    near(
        hunk,
        &noise,
        context,
        (0..hunk.lines.len()).rev(),
        &mut shown,
    );
    shown
}

/// Marks up to `context` context lines after each shown change, walking `order`. A noise line resets
/// nothing and uses up none of the distance.
fn near(
    hunk: &Hunk,
    noise: &[bool],
    context: usize,
    order: impl Iterator<Item = usize>,
    shown: &mut [bool],
) {
    let mut left = 0_usize;
    for index in order {
        let Some(line) = hunk.lines.get(index) else {
            continue;
        };
        if line.kind != LineKind::Context {
            left = if noise.get(index) == Some(&false) {
                context
            } else {
                left
            };
        } else if let Some(slot) = shown.get_mut(index).filter(|_| left > 0) {
            left = left.saturating_sub(1);
            *slot = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use ob_diffview::{Mode, Row};
    use ob_proto::gui::{BlockNote, HideReason};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::state::DiffState;

    /// An import swap, five unchanged lines, then a real change.
    const DIFF: &str = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,7 +1,7 @@\n-import a\n+import b\n one\n two\n three\n four\n five\n-total = 1\n+total = 2\ndiff --git a/Cargo.lock b/Cargo.lock\n--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -1 +1 @@\n-x\n+y\n";

    fn focus(path: &str, hidden: bool, blocks: &[Option<HideReason>]) -> FileFocus {
        FileFocus {
            note: FileNote {
                path: path.to_owned(),
                hidden,
                reason: None,
                same_as: None,
                hunks: vec![HunkNote {
                    blocks: blocks
                        .iter()
                        .map(|reason| BlockNote {
                            reason: reason.clone(),
                            note: None,
                        })
                        .collect(),
                }],
            },
            context: 1,
            relaxed_context: 3,
        }
    }

    fn state() -> DiffState {
        let mut state = DiffState::new(parse_diff(DIFF).unwrap_or_default(), Mode::Inline);
        state.set_focus(
            vec![
                Some(focus("a.ts", false, &[Some(HideReason::Imports), None])),
                Some(focus("Cargo.lock", true, &[None])),
            ],
            80,
        );
        state
    }

    /// One word per row: `F` file, `H` hunk, `C` context, `-`, `+`, `Gn` a gap of n lines.
    fn rows(state: &DiffState) -> String {
        let layout = state.layout();
        layout
            .window(0, layout.len())
            .iter()
            .map(|row| match row {
                Row::File { .. } => "F".to_owned(),
                Row::Hunk { .. } => "H".to_owned(),
                Row::Context { .. } => "C".to_owned(),
                Row::Removed { .. } => "-".to_owned(),
                Row::Added { .. } => "+".to_owned(),
                Row::Gap { lines, .. } => format!("G{lines}"),
                Row::Pair { .. } => "P".to_owned(),
                Row::Note { .. } | Row::Loose { .. } => "N".to_owned(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn noise_and_far_context_are_left_out_until_asked_for() {
        let mut state = state();
        let focused = rows(&state);
        state.toggle_relaxed(80);
        let relaxed = rows(&state);
        state.toggle_everything(80);

        assert_eq!(
            (focused, relaxed, rows(&state)),
            (
                "F H C - +".to_owned(),
                "F H C C C - +".to_owned(),
                "F H - + C C C C C - + F H - +".to_owned(),
            )
        );
    }

    #[test]
    fn a_hidden_file_is_stepped_over() {
        let mut state = state();

        assert_eq!(
            (state.next_file(80), state.goto_file(1, 80)),
            (false, false)
        );
    }

    #[test]
    fn a_hunk_with_a_hidden_change_says_so_until_everything_is_shown() {
        let mut state = state();
        state.next_hunk(80);
        let focused = state.cursor_hunk_hides_changes();
        state.toggle_everything(80);

        assert_eq!((focused, state.cursor_hunk_hides_changes()), (true, false));
    }

    #[test]
    fn a_noise_block_between_shown_lines_leaves_a_gap() {
        let diff = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,5 +1,5 @@\n-a = 1\n+a = 2\n one\n-import a\n+import b\n two\n-b = 1\n+b = 2\n";
        let mut state = DiffState::new(parse_diff(diff).unwrap_or_default(), Mode::Inline);
        state.set_focus(
            vec![Some(focus(
                "a.ts",
                false,
                &[None, Some(HideReason::Imports), None],
            ))],
            80,
        );

        assert_eq!(rows(&state), "F H - + C G2 C - +");
    }
}
