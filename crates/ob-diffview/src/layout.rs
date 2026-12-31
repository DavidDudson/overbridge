use std::collections::{HashMap, HashSet};

use ob_diff::{DiffLine, FileDiff, Hunk, LineKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HunkId {
    pub file: usize,
    pub hunk: usize,
}

/// Folded hunks show only their header row.
pub type Folds = HashSet<HunkId>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Shown {
    #[default]
    All,
    /// Not even the header.
    Hidden,
    /// Per hunk, per line. A hunk with no line shown is left out; one the list does not name is drawn whole.
    Lines(Vec<Vec<bool>>),
    /// As `Lines`, with a [`Row::Gap`] also before the first and after the last shown line of a hunk.
    Folded(Vec<Vec<bool>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Removed left, added right, paired by position in a change block.
    #[default]
    Split,
    Inline,
    /// As `Inline`, with each removed/added pair, matched by position, on one [`Row::Pair`].
    Words,
}

/// Line fields index `FileDiff::hunks[..].lines`; resolve them with [`line_of`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Row {
    File {
        file: usize,
    },
    /// Under the file header; `item` indexes the caller's list of what the file's functions and types did.
    Item {
        file: usize,
        item: usize,
    },
    /// Under the file header; `note` indexes the caller's own list.
    Note {
        file: usize,
        note: usize,
        /// 0 is the note's own row.
        part: usize,
    },
    /// At the top, for a note no file of the diff takes; `None` heads them.
    Loose {
        note: Option<usize>,
        part: usize,
    },
    Thread {
        file: Option<usize>,
        thread: usize,
        part: usize,
    },
    Hidden {
        file: Option<usize>,
    },
    Why {
        file: usize,
    },
    Risk {
        file: usize,
        risk: usize,
    },
    Hunk {
        id: HunkId,
        folded: bool,
    },
    /// `old` is the number in the old file; the new-file number is the line's `no`.
    Context {
        id: HunkId,
        line: usize,
        old: usize,
    },
    Removed {
        id: HunkId,
        line: usize,
    },
    Added {
        id: HunkId,
        line: usize,
    },
    /// Left out by a focused layout.
    Gap {
        id: HunkId,
        /// Index of the first line left out.
        from: usize,
        lines: usize,
    },
    /// Either side may be empty when a block has unequal removed and added counts.
    Pair {
        id: HunkId,
        removed: Option<usize>,
        added: Option<usize>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThreadSpot {
    pub thread: usize,
    pub rows: usize,
    pub line: Option<usize>,
    pub old: bool,
}

/// `shown` and `notes` are by file index; a file `shown` does not reach is drawn whole.
///
/// Each entry of `notes` puts a [`Row::Note`] under its file's header, and those of `loose` a [`Row::Loose`] section
/// above the first file.
#[derive(Debug, Clone, Copy, Default)]
pub struct Extras<'a> {
    pub shown: &'a [Shown],
    pub notes: &'a [Vec<usize>],
    /// Each `(note, line)` puts a [`Row::Note`] under that new-file line, or under the header of a file without it.
    pub under: &'a [Vec<(usize, usize)>],
    pub loose: &'a [usize],
    /// By note index, the rows it takes after its own.
    pub parts: &'a [usize],
    pub hidden: &'a [usize],
    pub why: &'a [usize],
    pub risks: &'a [Vec<(Option<usize>, usize)>],
    pub threads: &'a [Vec<ThreadSpot>],
    pub loose_threads: &'a [ThreadSpot],
    /// How many [`Row::Item`]s go under each file's header.
    pub items: &'a [usize],
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
    /// Each removed or added line that has one on the other side of its block, at the same place.
    partners: HashMap<(HunkId, usize), usize>,
    rows: Vec<Row>,
    file_starts: Vec<Option<usize>>,
}

#[must_use]
pub fn line_of(files: &[FileDiff], id: HunkId, line: usize) -> Option<&DiffLine> {
    files.get(id.file)?.hunks.get(id.hunk)?.lines.get(line)
}

impl Layout {
    #[must_use]
    pub fn build(files: &[FileDiff], mode: Mode, folds: &Folds) -> Self {
        Self::build_noted(files, mode, folds, Extras::default())
    }

    #[must_use]
    pub fn build_noted(files: &[FileDiff], mode: Mode, folds: &Folds, extras: Extras<'_>) -> Self {
        let Extras {
            shown,
            notes,
            under: below,
            loose,
            parts,
            hidden,
            why,
            risks,
            threads,
            loose_threads,
            items,
        } = extras;
        let mut layout = Self::default();
        if !loose.is_empty() {
            layout.rows.push(Row::Loose {
                note: None,
                part: 0,
            });
            layout.rows.extend(loose.iter().flat_map(|&note| {
                note_parts(parts, note).map(move |part| Row::Loose {
                    note: Some(note),
                    part,
                })
            }));
        }
        for spot in loose_threads {
            layout.rows.extend(thread_rows(None, spot));
        }
        for (file, diff) in files.iter().enumerate() {
            let (lines, ends) = match shown.get(file) {
                Some(Shown::Hidden) => {
                    layout.file_starts.push(None);
                    continue;
                }
                Some(Shown::Lines(hunks)) => (hunks.as_slice(), false),
                Some(Shown::Folded(hunks)) => (hunks.as_slice(), true),
                Some(Shown::All) | None => (&[][..], false),
            };
            layout.file_starts.push(Some(layout.rows.len()));
            layout.rows.push(Row::File { file });
            let listed = items.get(file).copied().unwrap_or(0);
            layout
                .rows
                .extend((0..listed).map(|item| Row::Item { file, item }));
            let under = notes.get(file).map_or(&[][..], Vec::as_slice);
            layout
                .rows
                .extend(under.iter().flat_map(|&note| note_rows(file, note, parts)));
            let flagged = risks.get(file).map_or(&[][..], Vec::as_slice);
            let at = |hunk: Option<usize>| {
                flagged
                    .iter()
                    .filter(move |(under, _)| *under == hunk)
                    .map(move |&(_, risk)| Row::Risk { file, risk })
            };
            layout.rows.extend(at(None));
            let top = layout.rows.len();
            let drawn = diff
                .hunks
                .iter()
                .enumerate()
                .map(|(hunk, body)| (hunk, body, lines.get(hunk).map(Vec::as_slice)))
                .filter(|(_, _, mask)| mask.is_none_or(|mask| mask.contains(&true)));
            for (hunk, body, mask) in drawn {
                let id = HunkId { file, hunk };
                let folded = folds.contains(&id);
                let header = layout.rows.len().saturating_add(1);
                push_hunk(&mut layout, id, body, (mode, folded), (mask, ends));
                layout.rows.splice(header..header, at(Some(hunk)));
            }
            if let Some(spots) = threads.get(file) {
                place_threads(&mut layout.rows, top, (file, diff), spots);
            }
            if let Some(notes) = below.get(file) {
                place_notes(&mut layout.rows, top, (file, diff), (notes, parts));
            }
        }
        if !hidden.is_empty() {
            layout.rows.push(Row::Hidden { file: None });
            layout.rows.extend(hidden.iter().flat_map(|&file| {
                let heading = why.contains(&file).then_some(Row::Why { file });
                heading
                    .into_iter()
                    .chain([Row::Hidden { file: Some(file) }])
            }));
        }
        layout
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.rows.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    #[must_use]
    pub fn row(&self, ix: usize) -> Option<&Row> {
        self.rows.get(ix)
    }

    /// The line a removed or added one is compared with, the same in every mode.
    #[must_use]
    pub fn partner(&self, id: HunkId, line: usize) -> Option<usize> {
        self.partners.get(&(id, line)).copied()
    }

    /// Clamped to the end.
    #[must_use]
    pub fn window(&self, start: usize, count: usize) -> &[Row] {
        let from = start.min(self.rows.len());
        let to = from.saturating_add(count).min(self.rows.len());
        self.rows.get(from..to).unwrap_or_default()
    }

    /// For a jump from the file tree; `None` for a file not drawn.
    #[must_use]
    pub fn file_row(&self, file: usize) -> Option<usize> {
        self.file_starts.get(file).copied().flatten()
    }
}

fn thread_rows(file: Option<usize>, spot: &ThreadSpot) -> impl Iterator<Item = Row> {
    let thread = spot.thread;
    (0..spot.rows).map(move |part| Row::Thread { file, thread, part })
}

fn holds(file: &FileDiff, row: &Row, line: usize, old: bool) -> bool {
    let found = |id: HunkId, at: Option<usize>, kind: LineKind| {
        let text = at.and_then(|at| file.hunks.get(id.hunk)?.lines.get(at));
        text.is_some_and(|text| text.kind == kind && text.no == line)
    };
    match *row {
        Row::Context {
            id,
            line: at,
            old: was,
        } => {
            if old {
                was == line
            } else {
                found(id, Some(at), LineKind::Context)
            }
        }
        Row::Removed { id, line: at } => old && found(id, Some(at), LineKind::Removed),
        Row::Added { id, line: at } => !old && found(id, Some(at), LineKind::Added),
        Row::Pair { id, removed, added } => {
            if old {
                found(id, removed, LineKind::Removed)
            } else {
                found(id, added, LineKind::Added)
            }
        }
        Row::File { .. }
        | Row::Item { .. }
        | Row::Note { .. }
        | Row::Loose { .. }
        | Row::Thread { .. }
        | Row::Hidden { .. }
        | Row::Why { .. }
        | Row::Risk { .. }
        | Row::Hunk { .. }
        | Row::Gap { .. } => false,
    }
}

fn place_threads(
    rows: &mut Vec<Row>,
    top: usize,
    (file, diff): (usize, &FileDiff),
    spots: &[ThreadSpot],
) {
    let wanted: Vec<_> = spots.iter().map(|spot| (spot.line, spot.old)).collect();
    place_under(rows, top, diff, &wanted, |at| {
        spots
            .get(at)
            .into_iter()
            .flat_map(move |spot| thread_rows(Some(file), spot))
    });
}

fn place_notes(
    rows: &mut Vec<Row>,
    top: usize,
    (file, diff): (usize, &FileDiff),
    (notes, parts): (&[(usize, usize)], &[usize]),
) {
    let wanted: Vec<_> = notes.iter().map(|&(_, line)| (Some(line), false)).collect();
    place_under(rows, top, diff, &wanted, |at| {
        notes
            .get(at)
            .into_iter()
            .flat_map(move |&(note, _)| note_rows(file, note, parts))
    });
}

fn note_parts(parts: &[usize], note: usize) -> impl Iterator<Item = usize> {
    0..=parts.get(note).copied().unwrap_or(0)
}

fn note_rows(file: usize, note: usize, parts: &[usize]) -> impl Iterator<Item = Row> {
    note_parts(parts, note).map(move |part| Row::Note { file, note, part })
}

/// Puts the rows of each `(line, old)` of `wanted` under its row at or past `top`, or at `top` without one.
fn place_under<Rows: IntoIterator<Item = Row>>(
    rows: &mut Vec<Row>,
    top: usize,
    diff: &FileDiff,
    wanted: &[(Option<usize>, bool)],
    below: impl Fn(usize) -> Rows,
) {
    let body = rows.split_off(top);
    let placed: Vec<Option<usize>> = wanted
        .iter()
        .map(|&(line, old)| {
            let line = line?;
            body.iter()
                .position(|row| holds(diff, row, line, old))
                .or_else(|| {
                    body.iter()
                        .position(|row| folded_over(diff, row, line, old))
                })
        })
        .collect();
    let under = |at: Option<usize>| {
        placed
            .iter()
            .enumerate()
            .filter(move |(_, have)| **have == at)
            .flat_map(|(wanted, _)| below(wanted))
    };
    rows.extend(under(None));
    for (at, row) in body.into_iter().enumerate() {
        rows.push(row);
        rows.extend(under(Some(at)));
    }
}

fn folded_over(file: &FileDiff, row: &Row, line: usize, old: bool) -> bool {
    let Row::Hunk { id, folded: true } = *row else {
        return false;
    };
    let Some(hunk) = file.hunks.get(id.hunk) else {
        return false;
    };
    if old {
        let start = first_old(hunk);
        let count = hunk
            .lines
            .iter()
            .filter(|text| text.kind != LineKind::Added);
        (start..start.saturating_add(count.count())).contains(&line)
    } else {
        hunk.lines
            .iter()
            .any(|text| text.kind != LineKind::Removed && text.no == line)
    }
}

/// A change block is flushed at each context line and at the end.
fn push_hunk(
    layout: &mut Layout,
    id: HunkId,
    hunk: &Hunk,
    (mode, folded): (Mode, bool),
    (shown, ends): (Option<&[bool]>, bool),
) {
    layout.rows.push(Row::Hunk { id, folded });
    if folded {
        return;
    }
    let lines = hunk.lines.as_slice();
    let (mut removed, mut added): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    // advances on context and removed lines
    let mut old = first_old(hunk);
    let (mut skipped, mut drawn) = (0_usize, false);
    for (line, text) in lines.iter().enumerate() {
        if shown.is_some_and(|shown| shown.get(line) == Some(&false)) {
            flush(layout, id, mode, &mut removed, &mut added);
            skipped = skipped.saturating_add(1);
            if text.kind != LineKind::Added {
                old = old.saturating_add(1);
            }
            continue;
        }
        if skipped > 0 && (drawn || ends) {
            let from = line.saturating_sub(skipped);
            layout.rows.push(Row::Gap {
                id,
                from,
                lines: skipped,
            });
        }
        (skipped, drawn) = (0, true);
        match text.kind {
            LineKind::Removed => {
                removed.push(line);
                old = old.saturating_add(1);
            }
            LineKind::Added => added.push(line),
            LineKind::Context => {
                flush(layout, id, mode, &mut removed, &mut added);
                layout.rows.push(Row::Context { id, line, old });
                old = old.saturating_add(1);
            }
        }
    }
    flush(layout, id, mode, &mut removed, &mut added);
    if skipped > 0 && ends {
        let from = lines.len().saturating_sub(skipped);
        layout.rows.push(Row::Gap {
            id,
            from,
            lines: skipped,
        });
    }
}

/// The old-side number of the first line. A hunk may carry context from above where its header starts.
fn first_old(hunk: &Hunk) -> usize {
    let start = |at, sign| {
        hunk.header
            .split_whitespace()
            .nth(at)
            .and_then(|range: &str| range.strip_prefix(sign))
            .and_then(|range| range.split(',').next())
            .and_then(|start| start.parse::<usize>().ok())
    };
    let lead = match (start(2, '+'), hunk.lines.first()) {
        (Some(new), Some(line)) if line.kind == LineKind::Context => new.saturating_sub(line.no),
        _ => 0,
    };
    start(1, '-').map_or(1, |old| old.saturating_sub(lead))
}

fn flush(
    layout: &mut Layout,
    id: HunkId,
    mode: Mode,
    removed: &mut Vec<usize>,
    added: &mut Vec<usize>,
) {
    layout.partners.extend(
        removed
            .iter()
            .zip(added.iter())
            .flat_map(|(&old, &new)| [((id, old), new), ((id, new), old)]),
    );
    match mode {
        Mode::Split => {
            let count = removed.len().max(added.len());
            layout.rows.extend((0..count).map(|ix| Row::Pair {
                id,
                removed: removed.get(ix).copied(),
                added: added.get(ix).copied(),
            }));
        }
        Mode::Inline => {
            layout
                .rows
                .extend(removed.iter().map(|&line| Row::Removed { id, line }));
            layout
                .rows
                .extend(added.iter().map(|&line| Row::Added { id, line }));
        }
        Mode::Words => {
            let paired = removed.len().min(added.len());
            layout.rows.extend(
                removed
                    .iter()
                    .zip(added.iter())
                    .map(|(&old, &new)| Row::Pair {
                        id,
                        removed: Some(old),
                        added: Some(new),
                    }),
            );
            layout.rows.extend(
                removed
                    .iter()
                    .skip(paired)
                    .map(|&line| Row::Removed { id, line }),
            );
            layout.rows.extend(
                added
                    .iter()
                    .skip(paired)
                    .map(|&line| Row::Added { id, line }),
            );
        }
    }
    removed.clear();
    added.clear();
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    const DIFF: &str = "diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,5 +1,6 @@
 one
-two
-three
+TWO
+THREE
+extra
 four
@@ -20,2 +21,2 @@
-x
+y
 z
diff --git a/b.rs b/b.rs
--- a/b.rs
+++ b/b.rs
@@ -1,2 +1,1 @@
-gone
 keep
";

    fn files() -> Vec<FileDiff> {
        parse_diff(DIFF).unwrap_or_default()
    }

    fn tag(row: &Row) -> String {
        match row {
            Row::File { file } => format!("F{file}"),
            Row::Note { note, .. } => format!("N{note}"),
            Row::Loose { note, .. } => note.map_or_else(|| "L".to_owned(), |num| format!("L{num}")),
            Row::Thread { thread, part, .. } => format!("T{thread}.{part}"),
            Row::Hunk { id, folded } => {
                format!("H{}.{}{}", id.file, id.hunk, if *folded { "!" } else { "" })
            }
            Row::Context { line, old, .. } => format!("C{line}/{old}"),
            Row::Hidden { file } => file.map_or_else(|| "X".to_owned(), |file| format!("X{file}")),
            Row::Gap { lines, .. } => format!("G{lines}"),
            Row::Why { file } => format!("Y{file}"),
            Row::Risk { file, risk } => format!("R{file}.{risk}"),
            Row::Item { file, item } => format!("I{file}.{item}"),
            Row::Removed { line, .. } => format!("-{line}"),
            Row::Added { line, .. } => format!("+{line}"),
            Row::Pair { removed, added, .. } => {
                let side =
                    |ix: &Option<usize>| ix.map_or_else(|| "_".to_owned(), |num| num.to_string());
                format!("P{}:{}", side(removed), side(added))
            }
        }
    }

    fn tags(layout: &Layout) -> Vec<String> {
        layout.window(0, layout.len()).iter().map(tag).collect()
    }

    #[test]
    fn split_pairs_blocks_by_position() {
        let layout = Layout::build(&files(), Mode::Split, &Folds::new());
        assert_eq!(
            tags(&layout),
            [
                "F0", "H0.0", "C0/1", "P1:3", "P2:4", "P_:5", "C6/4", "H0.1", "P0:1", "C2/21",
                "F1", "H1.0", "P0:_", "C1/2"
            ]
        );
    }

    #[test]
    fn inline_lists_removed_then_added() {
        let layout = Layout::build(&files(), Mode::Inline, &Folds::new());
        assert_eq!(
            tags(&layout)[..9],
            ["F0", "H0.0", "C0/1", "-1", "-2", "+3", "+4", "+5", "C6/4"]
        );
    }

    #[test]
    fn words_merges_pairs_and_leaves_the_rest_unified() {
        let layout = Layout::build(&files(), Mode::Words, &Folds::new());
        assert_eq!(
            tags(&layout)[..7],
            ["F0", "H0.0", "C0/1", "P1:3", "P2:4", "+5", "C6/4"]
        );
    }

    #[test]
    fn a_line_hidden_by_a_view_ends_the_block_its_partners_come_from() {
        let mask = vec![vec![true, true, false, true, true, true, true]];
        let layout = Layout::build_noted(
            &files(),
            Mode::Inline,
            &Folds::new(),
            Extras {
                shown: &[Shown::Lines(mask)],
                ..Extras::default()
            },
        );
        let id = HunkId { file: 0, hunk: 0 };
        assert_eq!(
            [1, 3, 4].map(|line| layout.partner(id, line)),
            [None, None, None]
        );
        let whole = Layout::build(&files(), Mode::Inline, &Folds::new());
        assert_eq!(
            [1, 2, 3, 4, 5].map(|line| whole.partner(id, line)),
            [Some(3), Some(4), Some(1), Some(2), None]
        );
    }

    #[test]
    fn folded_hunk_is_its_header_only() {
        let folds = Folds::from([HunkId { file: 0, hunk: 0 }]);
        let layout = Layout::build(&files(), Mode::Split, &folds);
        assert_eq!(tags(&layout)[..4], ["F0", "H0.0!", "H0.1", "P0:1"]);
    }

    #[test]
    fn a_folded_hunk_keeps_its_threads_under_its_header() {
        let spot = |thread, line, old| ThreadSpot {
            thread,
            rows: 1,
            line: Some(line),
            old,
        };
        let layout = Layout::build_noted(
            &files(),
            Mode::Split,
            &Folds::from([HunkId { file: 0, hunk: 1 }]),
            Extras {
                threads: &[vec![spot(0, 22, false), spot(1, 20, true)]],
                ..Extras::default()
            },
        );
        assert_eq!(tags(&layout)[7..11], ["H0.1!", "T0.0", "T1.0", "F1"]);
    }

    #[test]
    fn notes_sit_under_their_file_header() {
        let layout = Layout::build_noted(
            &files(),
            Mode::Split,
            &Folds::new(),
            Extras {
                notes: &[vec![], vec![2, 0]],
                loose: &[1],
                ..Extras::default()
            },
        );
        assert_eq!(tags(&layout)[..3], ["L", "L1", "F0"]);
        assert_eq!(tags(&layout)[12..16], ["F1", "N2", "N0", "H1.0"]);
        assert_eq!(layout.file_row(1), Some(12));
    }

    #[test]
    fn a_note_of_several_rows_stays_whole_under_its_line_and_above_the_files() {
        let layout = Layout::build_noted(
            &files(),
            Mode::Split,
            &Folds::new(),
            Extras {
                under: &[vec![(0, 1)]],
                loose: &[1],
                parts: &[2, 1],
                ..Extras::default()
            },
        );
        assert_eq!(
            tags(&layout)[..9],
            ["L", "L1", "L1", "F0", "H0.0", "C0/1", "N0", "N0", "N0"]
        );
    }

    #[test]
    fn hidden_files_are_listed_after_the_last_file() {
        let layout = Layout::build_noted(
            &files(),
            Mode::Split,
            &Folds::new(),
            Extras {
                shown: &[Shown::All, Shown::Hidden],
                hidden: &[1],
                ..Extras::default()
            },
        );
        assert_eq!(tags(&layout)[10..], ["X", "X1"]);
    }

    #[test]
    fn risks_sit_under_their_file_or_hunk_header_even_when_folded() {
        let layout = Layout::build_noted(
            &files(),
            Mode::Split,
            &Folds::from([HunkId { file: 0, hunk: 1 }]),
            Extras {
                risks: &[vec![(None, 0), (Some(1), 1)], vec![(Some(0), 2)]],
                ..Extras::default()
            },
        );
        let tags = tags(&layout);
        assert_eq!(tags[..3], ["F0", "R0.0", "H0.0"]);
        assert_eq!(
            tags[8..],
            ["H0.1!", "R0.1", "F1", "H1.0", "R1.2", "P0:_", "C1/2"]
        );
    }

    #[test]
    fn a_reason_heading_sits_above_the_first_hidden_file_of_its_group() {
        let layout = Layout::build_noted(
            &files(),
            Mode::Split,
            &Folds::new(),
            Extras {
                shown: &[Shown::Hidden, Shown::Hidden],
                hidden: &[0, 1],
                why: &[0],
                ..Extras::default()
            },
        );
        assert_eq!(tags(&layout), ["X", "Y0", "X0", "X1"]);
    }

    #[test]
    fn file_row_and_window_clamp() {
        let layout = Layout::build(&files(), Mode::Split, &Folds::new());
        assert_eq!(
            (layout.file_row(0), layout.file_row(1), layout.file_row(2)),
            (Some(0), Some(10), None)
        );
        assert_eq!(
            (layout.window(12, 99).len(), layout.window(99, 5).len()),
            (2, 0)
        );
    }

    #[test]
    fn context_above_a_header_s_start_counts_back_the_old_numbers() {
        let text = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -8,1 +8,1 @@\n-old\n+new\n";
        let mut files = parse_diff(text).expect("diff");
        let above = DiffLine {
            kind: LineKind::Context,
            text: "above".to_owned(),
            no: 7,
            no_newline: false,
        };
        if let Some(hunk) = files.first_mut().and_then(|file| file.hunks.first_mut()) {
            hunk.lines.insert(0, above);
        }

        let layout = Layout::build(&files, Mode::Inline, &Folds::new());
        let old: Vec<usize> = layout
            .window(0, layout.len())
            .iter()
            .filter_map(|row| match row {
                Row::Context { old, .. } => Some(*old),
                Row::File { .. }
                | Row::Item { .. }
                | Row::Note { .. }
                | Row::Loose { .. }
                | Row::Thread { .. }
                | Row::Hidden { .. }
                | Row::Why { .. }
                | Row::Risk { .. }
                | Row::Hunk { .. }
                | Row::Removed { .. }
                | Row::Added { .. }
                | Row::Gap { .. }
                | Row::Pair { .. } => None,
            })
            .collect();

        assert_eq!(old, [7]);
    }

    #[test]
    fn only_a_folded_mask_shows_the_gaps_at_a_hunk_s_ends() {
        let mask = vec![vec![false, false, true, false, false, false, false]];
        let drawn = |shown: Shown| {
            let extras = Extras {
                shown: &[shown],
                ..Extras::default()
            };
            tags(&Layout::build_noted(
                &files(),
                Mode::Inline,
                &Folds::new(),
                extras,
            ))[..5]
                .to_vec()
        };

        assert_eq!(
            (
                drawn(Shown::Lines(mask.clone())),
                drawn(Shown::Folded(mask))
            ),
            (
                ["F0", "H0.0", "-2", "H0.1", "-0"]
                    .map(String::from)
                    .to_vec(),
                ["F0", "H0.0", "G2", "-2", "G4"].map(String::from).to_vec(),
            )
        );
    }

    #[test]
    fn line_of_resolves_and_rejects_out_of_range() {
        let files = files();
        let got = |file, line| {
            line_of(&files, HunkId { file, hunk: 0 }, line).map(|got| got.text.as_str())
        };
        assert_eq!(
            (got(0, 1), got(0, 99), got(9, 0)),
            (Some("two"), None, None)
        );
    }
}
