use std::collections::BTreeSet;
use std::ops::Range;

use ob_diff::{DiffLine, FileDiff, Hunk, LineKind};
use ob_diffview::{HunkId, Shown};
use ob_proto::gui::{BlockNote, FileNote, HideReason, HunkNote};

use crate::fold::{Own, fold, places};
use crate::prefs::Signatures;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFocus {
    pub note: FileNote,
    /// Unchanged lines kept on each side of a change.
    pub context: u32,
    /// `context` once relaxed.
    pub relaxed_context: u32,
}

#[must_use]
pub fn reasons(note: &FileNote) -> Vec<&HideReason> {
    if let Some(reason) = &note.reason {
        return vec![reason];
    }
    let blocks = note.hunks.iter().flat_map(|hunk| &hunk.blocks);
    let mut found: Vec<&HideReason> = Vec::new();
    for reason in blocks.filter_map(|block| block.reason.as_ref()) {
        if !found.contains(&reason) {
            found.push(reason);
        }
    }
    found
}
/// The reasons of a hidden file, and the file it repeats.
#[must_use]
pub fn why_hidden(note: &FileNote) -> String {
    let why: Vec<&str> = reasons(note).iter().map(|reason| reason.as_str()).collect();
    let why = why.join(", ");
    match &note.same_as {
        Some(same) => format!("{why} (same as {same})"),
        None => why,
    }
}

#[must_use]
pub const fn safe_to_skip(reason: HideReason) -> Option<&'static str> {
    Some(match reason {
        HideReason::Format => "Only spacing and line breaks changed",
        HideReason::Imports => "Only import lines changed",
        HideReason::Moved => "The same code, moved to another place",
        HideReason::Comments => "Only comments changed, no code",
        HideReason::Generated => "Generated file: review its source instead",
        HideReason::Renamed => "Only the name of the file changed",
        HideReason::Mode => "Only the file mode changed",
        HideReason::Tests => "A new test or story file, which ships no product code",
        HideReason::Repeated => "The same edit, line for line, as a file shown above",
        HideReason::Docs => "Documentation only. Agent instruction files are never hidden.",
        HideReason::Identifiers => {
            "One name became another the same way everywhere, and no added line uses the old one."
        }
        HideReason::Threaded => {
            "The same words were added or removed on several lines, and the first is shown."
        }
        HideReason::Modifiers => "Only export, readonly, declare or override changed",
        HideReason::Mirrors => "Restates a setting that another changed file already names",
        HideReason::Unknown => return None,
    })
}

/// A run of new-side lines the user opened in a file, by path and which of that path it is.
pub(crate) type Opened = BTreeSet<((String, usize), usize, usize)>;

/// The view choices the mask is built from.
#[derive(Clone, Copy)]
pub(crate) struct Choices {
    pub(crate) relaxed: bool,
    pub(crate) signatures: Signatures,
    /// Leave out the blocks an agent judged routine.
    pub(crate) matters: bool,
}

/// True for a block an agent judged routine. A block with no verdict, or one hidden as noise already, is not.
pub(crate) fn routine(block: &BlockNote) -> bool {
    block.reason.is_none() && block.judged.as_ref().is_some_and(|judged| !judged.matters)
}

/// What the shown blocks of a hunk say of why they matter, each label once.
pub(crate) fn verdicts(note: &HunkNote) -> Vec<String> {
    let mut seen = BTreeSet::new();

    note.blocks
        .iter()
        .filter(|block| block.reason.is_none() && !routine(block))
        .map(|block| {
            block.judged.as_ref().map_or_else(
                || "not judged yet".to_owned(),
                |judged| {
                    format!(
                        "{} \u{b7} {}: {}",
                        judged.rule,
                        judged.by.as_str(),
                        judged.why
                    )
                },
            )
        })
        .filter(|label| seen.insert(label.clone()))
        .collect()
}

/// `padded` marks the files drawn by function, whose hunks [`crate::fold::pad`] grew.
#[must_use]
pub(crate) fn shown(
    files: &[FileDiff],
    focus: &[Option<FileFocus>],
    padded: &[Option<Own>],
    choices: Choices,
    opened: &Opened,
) -> Vec<Shown> {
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
            let context = if choices.relaxed {
                focus.relaxed_context
            } else {
                focus.context
            };
            let context = usize::try_from(context).unwrap_or(usize::MAX);
            let mut mask: Vec<Vec<bool>> = file
                .hunks
                .iter()
                .enumerate()
                .map(|(at, hunk)| {
                    hunk_lines(hunk, focus.note.hunks.get(at), context, choices.matters)
                })
                .collect();
            let source = padded
                .get(index)
                .and_then(Option::as_ref)
                .and(focus.note.source.as_ref());
            if let Some(source) = source {
                let noise: Vec<Vec<bool>> = file
                    .hunks
                    .iter()
                    .enumerate()
                    .map(|(at, hunk)| noise(hunk, focus.note.hunks.get(at), choices.matters))
                    .collect();
                fold(file, &mut mask, &noise, &source.items, choices.signatures);
            }
            let before = files.iter().take(index);
            let nth = before.filter(|one| one.path == file.path).count();
            open(file, nth, &mut mask, opened);
            if source.is_some() {
                Shown::Folded(mask)
            } else {
                Shown::Lines(mask)
            }
        })
        .collect()
}

fn open(file: &FileDiff, nth: usize, mask: &mut [Vec<bool>], opened: &Opened) {
    let ranges: Vec<(usize, usize)> = opened
        .iter()
        .filter(|((path, at), _, _)| *path == file.path && *at == nth)
        .map(|&(_, first, last)| (first, last))
        .collect();
    if ranges.is_empty() {
        return;
    }
    for (hunk, mask) in file.hunks.iter().zip(mask) {
        let first = hunk.lines.first().map_or(1, |text| text.no);
        for (at, shown) in places(first, &hunk.lines).zip(mask) {
            *shown |= ranges.iter().any(|&(from, to)| (from..=to).contains(&at));
        }
    }
}

/// Why the changes among `lines` of a hunk are hidden: the reason of the first hidden block they reach.
#[must_use]
pub(crate) fn reason_in(hunk: &Hunk, note: &HunkNote, lines: Range<usize>) -> Option<HideReason> {
    first_in(hunk, note, lines, |block| block.reason)
}

/// The first answer of `pick` among the blocks with a changed line in `lines`.
pub(crate) fn first_in<T>(
    hunk: &Hunk,
    note: &HunkNote,
    lines: Range<usize>,
    pick: impl Fn(&BlockNote) -> Option<T>,
) -> Option<T> {
    let mut block = 0_usize;
    let mut inside = false;
    for (at, line) in hunk.lines.iter().enumerate().take(lines.end) {
        if line.kind == LineKind::Context {
            if inside {
                block = block.saturating_add(1);
            }
            inside = false;
            continue;
        }
        inside = true;
        let found = note.blocks.get(block).and_then(&pick);
        if at >= lines.start && found.is_some() {
            return found;
        }
    }
    None
}

/// The mask that draws what the diff itself holds and none of the padding.
#[must_use]
pub(crate) fn unpadded(file: &FileDiff, own: Option<&Own>) -> Shown {
    let Some(own) = own else {
        return Shown::All;
    };
    Shown::Lines(
        file.hunks
            .iter()
            .zip(own)
            .map(|(hunk, own)| (0..hunk.lines.len()).map(|at| own.contains(&at)).collect())
            .collect(),
    )
}

fn changed(line: &DiffLine) -> bool {
    line.kind != LineKind::Context
}

fn left_out(hunk: &Hunk, mask: &[bool]) -> usize {
    hunk.lines
        .iter()
        .zip(mask)
        .filter(|(line, drawn)| changed(line) && !**drawn)
        .count()
}

#[must_use]
pub(crate) fn hides_change(files: &[FileDiff], mask: &[Shown], id: HunkId) -> bool {
    let hunk = files.get(id.file).and_then(|file| file.hunks.get(id.hunk));
    let lines = match mask.get(id.file) {
        Some(Shown::Lines(hunks) | Shown::Folded(hunks)) => hunks.get(id.hunk),
        _ => None,
    };
    hunk.zip(lines)
        .is_some_and(|(hunk, lines)| left_out(hunk, lines) > 0)
}

#[must_use]
pub(crate) fn hidden(files: &[FileDiff], mask: &[Shown]) -> (usize, u64) {
    let (mut whole, mut lines) = (0_usize, 0_usize);
    for (file, shown) in files.iter().zip(mask) {
        lines = lines.saturating_add(match shown {
            Shown::All => 0,
            Shown::Hidden => {
                whole = whole.saturating_add(1);
                let all = file.hunks.iter().flat_map(|hunk| &hunk.lines);
                all.filter(|line| changed(line)).count()
            }
            Shown::Lines(hunks) | Shown::Folded(hunks) => file
                .hunks
                .iter()
                .zip(hunks)
                .map(|(hunk, mask)| left_out(hunk, mask))
                .sum(),
        });
    }
    (whole, u64::try_from(lines).unwrap_or(u64::MAX))
}

/// True for lines in a change block the analysis hides; a block is a run of changed lines between context lines.
fn noise(hunk: &Hunk, note: Option<&HunkNote>, matters: bool) -> Vec<bool> {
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
                .is_some_and(|block| block.reason.is_some() || (matters && routine(block)))
        })
        .collect()
}

/// Changed lines left to read, plus `context` unchanged lines on each side.
fn hunk_lines(hunk: &Hunk, note: Option<&HunkNote>, context: usize, matters: bool) -> Vec<bool> {
    let noise = noise(hunk, note, matters);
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

/// Marks up to `context` context lines after each shown change, walking `order`. A noise line resets nothing and uses up none of the distance.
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
    use ob_action::{FindingSeverity, HeldMark};
    use ob_diff::parse_diff;
    use ob_diffview::{Mode, Row};
    use ob_proto::gui::{Decider, Judged};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::findings::Findings;
    use crate::list::{ListRow, RepoSection};
    use crate::state::{DiffState, Move};

    /// Import swap, five unchanged lines, then a real change.
    const DIFF: &str = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,7 +1,7 @@\n-import a\n+import b\n one\n two\n three\n four\n five\n-total = 1\n+total = 2\ndiff --git a/Cargo.lock b/Cargo.lock\n--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -1 +1 @@\n-x\n+y\n";

    fn focus(path: &str, hidden: bool, blocks: &[Option<HideReason>]) -> FileFocus {
        FileFocus {
            note: FileNote {
                path: path.to_owned(),
                hidden,
                reason: None,
                same_as: None,
                items: Vec::new(),
                text: Vec::new(),
                source: None,
                hunks: vec![HunkNote {
                    blocks: blocks
                        .iter()
                        .map(|reason| BlockNote {
                            reason: *reason,
                            note: None,
                            key: None,
                            judged: None,
                        })
                        .collect(),
                    item: None,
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

    #[test]
    fn going_to_an_edit_inside_a_skipped_run_opens_the_file() {
        let mut state = state();
        state.restart_edits();

        state.goto_edit(0, 80);

        assert_eq!(state.cursor_target(), Some((0, Some(1))));
    }

    #[test]
    fn the_file_list_leaves_out_hidden_files_until_everything_is_shown() {
        let repos = vec![RepoSection {
            name: "app".to_owned(),
            error: None,
            files: 2,
            head: None,
            index: None,
        }];
        let files = |state: &DiffState| -> Vec<usize> {
            state
                .listed()
                .iter()
                .filter_map(|row| match row {
                    ListRow::File { file, .. } => Some(*file),
                    ListRow::Repo { .. } => None,
                })
                .collect()
        };
        let mut state = state();
        state.set_repos(repos);
        let before = files(&state);
        state.toggle_everything(80);
        assert_eq!((before, files(&state)), (vec![0], vec![0, 1]));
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
                Row::Thread { .. } => "T".to_owned(),
                Row::Why { file } => format!("Y{file}"),
                Row::Risk { .. } => "R".to_owned(),
                Row::Item { .. } => "I".to_owned(),
                Row::Hidden { file } => {
                    file.map_or_else(|| "X".to_owned(), |file| format!("X{file}"))
                }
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
                "F H C - + X X1".to_owned(),
                "F H C C C - + X X1".to_owned(),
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
    fn a_hidden_file_opens_from_its_row_stays_open_over_a_reload_and_closes_again() {
        let mut state = state();
        state.move_cursor(Move::Down(usize::MAX), 80);
        state.toggle_hidden(80);
        let opened = (rows(&state), state.current_file(), state.hidden());

        let files = parse_diff(&format!(
            "diff --git a/z.ts b/z.ts\n--- a/z.ts\n+++ b/z.ts\n@@ -1 +1 @@\n-p\n+q\n{DIFF}"
        ))
        .unwrap_or_default();
        let mut focused = state.focus().to_vec();
        focused.insert(0, None);
        let mut reloaded = state.replaced(files, focused);
        let after = rows(&reloaded);
        reloaded.move_cursor(Move::Down(usize::MAX), 80);
        reloaded.toggle_hidden(80);

        assert_eq!(
            (opened, after, rows(&reloaded)),
            (
                ("F H C - + F H - + X X1".to_owned(), Some(1), (0, 2)),
                "F H - + F H C - + F H - + X X2".to_owned(),
                "F H - + F H C - + X X2".to_owned(),
            )
        );
    }

    #[test]
    fn a_file_is_hidden_for_its_own_reason_or_else_for_each_of_its_blocks() {
        let blocks = [
            Some(HideReason::Imports),
            Some(HideReason::Format),
            Some(HideReason::Imports),
        ];
        let mut own = focus("a.ts", true, &blocks).note;
        let from_blocks = reasons(&own)
            .into_iter()
            .map(|reason| reason.as_str())
            .collect::<Vec<_>>()
            .join(",");
        own.reason = Some(HideReason::Generated);

        assert_eq!(
            (from_blocks.as_str(), reasons(&own)),
            ("imports,format", vec![&HideReason::Generated])
        );
    }

    #[test]
    fn file_steps_from_the_hidden_section_go_back_to_the_last_drawn_file_only() {
        let mut state = state();
        state.move_cursor(Move::Down(usize::MAX), 80);
        state.move_cursor(Move::Up(1), 80);
        let listed = state.cursor();

        let onward = (state.next_file(80), state.cursor());
        let back = state.prev_file(80);

        assert_eq!(
            (onward, back, state.current_file()),
            ((false, listed), true, Some(0))
        );
    }

    #[test]
    fn enter_opens_nothing_off_a_hidden_row() {
        let mut state = state();

        assert!(!state.toggle_hidden(80));
    }

    #[test]
    fn hidden_files_of_one_reason_are_listed_together() {
        let diff = ["a.ts", "b.ts", "c.ts"]
            .map(|path| {
                format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-x\n+y\n")
            })
            .concat();
        let hidden = |path, reason| Some(focus(path, true, &[Some(reason)]));
        let mut state = DiffState::new(parse_diff(&diff).unwrap_or_default(), Mode::Inline);
        state.set_focus(
            vec![
                hidden("a.ts", HideReason::Moved),
                hidden("b.ts", HideReason::Format),
                hidden("c.ts", HideReason::Moved),
            ],
            80,
        );

        assert_eq!(rows(&state), "X Y1 X1 Y0 X0 X2");
    }

    #[test]
    fn a_reason_heading_counts_as_its_file_and_stays_put_when_another_heads_the_group() {
        let diff = ["a.ts", "b.ts"]
            .map(|path| {
                format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-x\n+y\n")
            })
            .concat();
        let hidden = |path, reason| Some(focus(path, true, &[Some(reason)]));
        let mut state = DiffState::new(parse_diff(&diff).unwrap_or_default(), Mode::Inline);
        let moved = hidden("b.ts", HideReason::Moved);
        state.set_focus(vec![None, moved.clone()], 80);
        state.pick_row(rows(&state).split(' ').count().saturating_sub(2), 80);
        let on_heading = (state.on_hidden_file(), state.current_file());
        state.set_focus(vec![hidden("a.ts", HideReason::Moved), moved], 80);

        assert_eq!(
            (on_heading, rows(&state), state.cursor()),
            ((true, Some(1)), "X Y0 X0 X1".to_owned(), 3)
        );
    }

    #[test]
    fn a_reason_with_no_sentence_gets_no_heading() {
        let mut state = state();
        state.set_focus(
            vec![
                Some(focus("a.ts", true, &[Some(HideReason::Comments)])),
                Some(focus("Cargo.lock", true, &[Some(HideReason::Unknown)])),
            ],
            80,
        );

        assert_eq!(rows(&state), "X X1 Y0 X0");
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
    fn churn_counts_hidden_files_and_hunks_and_says_why_once_they_are_drawn() {
        let mut state = state();
        let imports = HunkId { file: 0, hunk: 0 };
        let focused = (
            state.churn(),
            state.hunk_churn(imports),
            state.file_churn(1),
        );
        state.toggle_everything(80);
        let all = (
            state.churn(),
            state.hunk_churn(imports),
            state.file_churn(1),
        );

        assert_eq!(
            (focused, all),
            (
                (2, None, None),
                (2, Some("imports".to_owned()), Some(String::new()))
            )
        );
    }

    #[test]
    fn only_a_routine_change_is_left_out_and_toggling_back_restores_the_diff() {
        let judged = |matters| Judged {
            matters,
            rule: if matters { "core" } else { "routine" }.to_owned(),
            by: Decider::Agent,
            why: "retries".to_owned(),
        };
        let mut first = focus("a.ts", false, &[None, None]);
        for (block, matters) in first
            .note
            .hunks
            .iter_mut()
            .flat_map(|hunk| &mut hunk.blocks)
            .zip([false, true])
        {
            block.judged = Some(judged(matters));
        }
        let files = parse_diff(DIFF).unwrap_or_default();
        let lock = files.get(1).map(|file| focus(&file.path, false, &[None]));
        let mut state = DiffState::new(files, Mode::Inline);
        state.set_focus(vec![Some(first), lock], 80);
        let hunk = HunkId { file: 0, hunk: 0 };
        let before = rows(&state);

        state.toggle_matters(80);
        let reasons = (state.gap_reason(hunk, 0, 2), state.gap_reason(hunk, 2, 5));
        let filtered = (
            rows(&state),
            state.routine_count(),
            state.hunk_verdicts(hunk),
        );
        let unjudged = state.hunk_verdicts(HunkId { file: 1, hunk: 0 });
        state.toggle_everything(80);
        let everything = (rows(&state), state.hunk_verdicts(hunk));
        state.toggle_everything(80);
        state.toggle_matters(80);

        assert_eq!(
            filtered,
            (
                "F H C - + F H - +".to_owned(),
                1,
                vec!["core \u{b7} agent: retries".to_owned()]
            )
        );
        assert_eq!(
            reasons,
            (Some("An agent judged these changes routine"), None)
        );
        assert_eq!(unjudged, ["not judged yet"]);
        assert_eq!(
            everything,
            ("F H - + C C C C C - + F H - +".to_owned(), Vec::new())
        );
        assert_eq!(rows(&state), before);
    }

    #[test]
    fn a_diff_with_nothing_hidden_has_no_churn() {
        let state = DiffState::new(parse_diff(DIFF).unwrap_or_default(), Mode::Inline);

        assert_eq!(state.churn(), 0);
    }

    #[test]
    fn what_is_left_out_is_counted_in_either_view() {
        let mut state = state();
        let focused = state.hidden();
        state.toggle_everything(80);

        assert_eq!((focused, state.hidden()), ((1, 4), (1, 4)));
    }

    #[test]
    fn a_file_with_a_held_finding_is_neither_hidden_nor_counted() {
        let mut state = state();
        let held = Findings::new(vec![HeldMark {
            repo: String::new(),
            file: "Cargo.lock".to_owned(),
            line: 1,
            severity: FindingSeverity::Nit,
            keep: true,
            stale: false,
            summary: "s".to_owned(),
        }]);
        state.set_findings(held, 80);

        assert_eq!((state.hidden(), state.next_file(80)), ((0, 2), true));
    }

    #[test]
    fn hiding_the_file_under_the_cursor_moves_to_the_nearest_drawn_one() {
        let mut state = state();
        state.toggle_everything(80);
        state.goto_file(1, 80);
        state.toggle_everything(80);

        assert_eq!(state.current_file(), Some(0));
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
