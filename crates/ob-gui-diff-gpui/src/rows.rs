//! What a row of the diff draws: line numbers, tone and the text cut into plain and emphasised segments. Pure, so
//! the element only maps these to colours and divs.

use ob_diff::{DiffLine, FileDiff, FileStatus, LineKind};
use ob_diffview::{HunkId, Mode, Row, Span, SpanCache, line_of};
use ob_gui_api::Token;

use crate::syntax::{Colour, Syntax};

/// A piece of a line; `changed` marks the words the word diff found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// The text of the piece.
    pub text: String,
    /// Whether the word diff marked it changed.
    pub changed: bool,
    /// The syntax colour slot of the piece, when the grammar gave it one.
    pub token: Option<Token>,
}

/// The background family of a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// An unchanged line.
    Context,
    /// An added line.
    Added,
    /// A removed line.
    Removed,
}

/// One side of a row: a line with its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The line number in its file.
    pub number: usize,
    /// The tone the cell is filled with.
    pub tone: Tone,
    /// The text, in order.
    pub segments: Vec<Segment>,
}

/// A row ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowView {
    /// Lines the focused view left out.
    Gap { lines: usize },
    /// A file header.
    File {
        /// The folder of the path with its slash, led by the old path for a rename; empty at the top of the repo.
        folder: String,
        /// The file name.
        name: String,
        /// The status of an added, deleted or binary file.
        tag: Option<String>,
        /// Lines added.
        added: usize,
        /// Lines removed.
        removed: usize,
    },
    /// A hunk header.
    Hunk {
        /// The `@@` line.
        header: String,
        /// Whether the hunk's lines are hidden.
        folded: bool,
    },
    /// One line across the whole width (inline mode).
    Line {
        /// Number in the old file, none for an added line.
        old: Option<usize>,
        /// Number in the new file, none for a removed line.
        new: Option<usize>,
        /// The text.
        cell: Cell,
    },
    /// Two halves (split mode); a side is empty when its block has fewer lines.
    Split {
        /// The old side.
        left: Option<Cell>,
        /// The new side.
        right: Option<Cell>,
    },
}

const fn tone_of(kind: LineKind) -> Tone {
    match kind {
        LineKind::Context => Tone::Context,
        LineKind::Added => Tone::Added,
        LineKind::Removed => Tone::Removed,
    }
}

fn plain(text: &str) -> Vec<Segment> {
    vec![Segment {
        text: text.to_owned(),
        changed: false,
        token: None,
    }]
}

fn cut(text: &str, spans: &[Span]) -> Vec<Segment> {
    let segments: Vec<Segment> = spans
        .iter()
        .filter_map(|span| {
            Some(Segment {
                text: text.get(span.start..span.end)?.to_owned(),
                changed: span.changed,
                token: None,
            })
        })
        .collect();
    if segments
        .iter()
        .map(|segment| segment.text.len())
        .sum::<usize>()
        == text.len()
    {
        segments
    } else {
        plain(text)
    }
}

/// Splits `segments` (which cover a line from byte 0) at the ends of `colours` and tags each piece.
fn paint(segments: Vec<Segment>, colours: &[Colour]) -> Vec<Segment> {
    if colours.is_empty() {
        return segments;
    }
    let mut painted = Vec::new();
    let mut offset = 0_usize;
    for segment in segments {
        let end = offset.saturating_add(segment.text.len());
        let mut cuts: Vec<usize> = colours
            .iter()
            .flat_map(|colour| [colour.range.start, colour.range.end])
            .filter(|cut| *cut > offset && *cut < end)
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        cuts.push(end);
        let mut from = offset;
        for cut in cuts {
            let piece = segment
                .text
                .get(from.saturating_sub(offset)..cut.saturating_sub(offset));
            let token = colours
                .iter()
                .find(|colour| colour.range.start <= from && from < colour.range.end)
                .map(|colour| colour.token);
            match piece {
                Some(text) => painted.push(Segment {
                    text: text.to_owned(),
                    changed: segment.changed,
                    token,
                }),
                None => return plain_of(&painted, &segment),
            }
            from = cut;
        }
        offset = end;
    }
    painted
}

/// A cut that fell inside a character: keep the pieces so far and the rest of the segment unpainted.
fn plain_of(done: &[Segment], rest: &Segment) -> Vec<Segment> {
    let mut all = done.to_vec();
    all.push(rest.clone());
    all
}

const fn cell(line: &DiffLine, segments: Vec<Segment>) -> Cell {
    Cell {
        number: line.no,
        tone: tone_of(line.kind),
        segments,
    }
}

/// A cell of line `index` of hunk `id` with the segments' syntax colours.
fn styled(
    files: &[FileDiff],
    id: HunkId,
    index: usize,
    segments_of: impl FnOnce(&DiffLine) -> Vec<Segment>,
    syntax: &mut Syntax,
) -> Option<Cell> {
    let line = line_of(files, id, index)?;
    let colours = syntax.line(files, id, index);
    Some(cell(line, paint(segments_of(line), colours)))
}

fn whole(files: &[FileDiff], id: HunkId, index: usize, syntax: &mut Syntax) -> Option<Cell> {
    styled(files, id, index, |line| plain(&line.text), syntax)
}

fn file_header(file: &FileDiff) -> RowView {
    let split = file.path.rfind('/').map_or(0, |at| at.saturating_add(1));
    let (directory, name) = file.path.split_at(split);
    let folder = if file.status == FileStatus::Renamed {
        format!("{} -> {directory}", file.old_path)
    } else {
        directory.to_owned()
    };
    let status = matches!(file.status, FileStatus::Added | FileStatus::Deleted)
        .then(|| file.status.as_str());
    let tags: Vec<&str> = status
        .into_iter()
        .chain(file.binary.then_some("binary"))
        .collect();
    let count = |kind| {
        file.hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.kind == kind)
            .count()
    };
    RowView::File {
        folder,
        name: name.to_owned(),
        tag: (!tags.is_empty()).then(|| tags.join(", ")),
        added: count(LineKind::Added),
        removed: count(LineKind::Removed),
    }
}

fn pair(
    files: &[FileDiff],
    id: HunkId,
    sides: (usize, usize),
    (cache, syntax): (&mut SpanCache, &mut Syntax),
) -> RowView {
    let (Some(old), Some(new)) = (line_of(files, id, sides.0), line_of(files, id, sides.1)) else {
        return RowView::Split {
            left: None,
            right: None,
        };
    };
    let (old_spans, new_spans) = cache.pair(&old.text, &new.text);
    let left = styled(
        files,
        id,
        sides.0,
        |line| cut(&line.text, old_spans),
        syntax,
    );
    let right = styled(
        files,
        id,
        sides.1,
        |line| cut(&line.text, new_spans),
        syntax,
    );
    RowView::Split { left, right }
}

/// The view of one layout row. `None` when the row points at nothing (a stale layout).
pub fn row_view(
    files: &[FileDiff],
    row: &Row,
    mode: Mode,
    (cache, syntax): (&mut SpanCache, &mut Syntax),
) -> Option<RowView> {
    Some(match *row {
        Row::File { file } => file_header(files.get(file)?),
        Row::Hunk { id, folded } => RowView::Hunk {
            header: files.get(id.file)?.hunks.get(id.hunk)?.header.clone(),
            folded,
        },
        Row::Gap { lines, .. } => RowView::Gap { lines },
        Row::Context { id, line, old } => {
            let new = whole(files, id, line, syntax)?;
            match mode {
                Mode::Inline => RowView::Line {
                    old: Some(old),
                    new: Some(new.number),
                    cell: new,
                },
                Mode::Split => RowView::Split {
                    left: Some(Cell {
                        number: old,
                        ..new.clone()
                    }),
                    right: Some(new),
                },
            }
        }
        Row::Removed { id, line } => {
            let cell = whole(files, id, line, syntax)?;
            RowView::Line {
                old: Some(cell.number),
                new: None,
                cell,
            }
        }
        Row::Added { id, line } => {
            let cell = whole(files, id, line, syntax)?;
            RowView::Line {
                old: None,
                new: Some(cell.number),
                cell,
            }
        }
        Row::Pair {
            id,
            removed: Some(old),
            added: Some(new),
        } => pair(files, id, (old, new), (cache, syntax)),
        Row::Pair { id, removed, added } => RowView::Split {
            left: removed.and_then(|line| whole(files, id, line, syntax)),
            right: added.and_then(|line| whole(files, id, line, syntax)),
        },
    })
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use ob_diffview::{Folds, Layout};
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

    fn views(mode: Mode) -> Vec<RowView> {
        let files = parse_diff(DIFF).unwrap_or_default();
        let layout = Layout::build(&files, mode, &Folds::new());
        let mut cache = SpanCache::new(16);
        let mut syntax = Syntax::new(0);
        layout
            .window(0, layout.len())
            .iter()
            .filter_map(|row| row_view(&files, row, mode, (&mut cache, &mut syntax)))
            .collect()
    }

    #[test]
    fn a_split_pair_marks_the_changed_word_on_both_sides() {
        let rows = views(Mode::Split);
        let Some(RowView::Split {
            left: Some(left),
            right: Some(right),
        }) = rows.get(3).cloned()
        else {
            panic!("row 3 is not a full pair: {rows:?}");
        };
        let changed = |cell: &Cell| -> Vec<String> {
            cell.segments
                .iter()
                .filter(|segment| segment.changed)
                .map(|segment| segment.text.clone())
                .collect()
        };
        assert_eq!(
            (changed(&left), changed(&right), left.number, right.number),
            (vec!["two".to_owned()], vec!["three".to_owned()], 2, 2)
        );
        let joined = |cell: &Cell| {
            cell.segments
                .iter()
                .map(|segment| segment.text.as_str())
                .collect::<String>()
        };
        assert_eq!(
            (joined(&left), joined(&right)),
            ("let two = 2;".to_owned(), "let three = 2;".to_owned())
        );
    }

    #[test]
    fn inline_rows_carry_the_number_of_the_side_they_belong_to() {
        let rows = views(Mode::Inline);
        let numbers: Vec<(Option<usize>, Option<usize>)> = rows
            .iter()
            .filter_map(|row| match row {
                RowView::Line { old, new, .. } => Some((*old, *new)),
                RowView::File { .. }
                | RowView::Gap { .. }
                | RowView::Hunk { .. }
                | RowView::Split { .. } => None,
            })
            .collect();
        assert_eq!(
            numbers,
            vec![
                (Some(1), Some(1)),
                (Some(2), None),
                (None, Some(2)),
                (Some(3), Some(3)),
                (Some(20), None),
                (None, Some(20)),
                (Some(21), Some(21)),
            ]
        );
    }

    #[test]
    fn a_file_header_splits_the_path_and_tags_the_status() {
        let cases = [
            (
                "diff --git a/src/a/b.rs b/src/a/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/a/b.rs\n@@ -0,0 +1 @@\n+x\n",
                ("src/a/", "b.rs", Some("added"), 1, 0),
            ),
            (
                "diff --git a/old.rs b/src/new.rs\nsimilarity index 100%\nrename from old.rs\nrename to src/new.rs\n",
                ("old.rs -> src/", "new.rs", None, 0, 0),
            ),
        ];
        for (patch, expected) in cases {
            let header = parse_diff(patch)
                .unwrap_or_default()
                .first()
                .map(file_header);
            let Some(RowView::File {
                folder,
                name,
                tag,
                added,
                removed,
            }) = header
            else {
                panic!("no header for {patch}");
            };
            assert_eq!(
                (
                    folder.as_str(),
                    name.as_str(),
                    tag.as_deref(),
                    added,
                    removed
                ),
                expected
            );
        }
    }

    #[test]
    fn headers_name_the_file_and_the_hunk() {
        let rows = views(Mode::Split);
        assert_eq!(
            (rows.first().cloned(), rows.get(1).cloned()),
            (
                Some(RowView::File {
                    folder: String::new(),
                    name: "a.rs".to_owned(),
                    tag: None,
                    added: 2,
                    removed: 2
                }),
                Some(RowView::Hunk {
                    header: "@@ -1,4 +1,4 @@".to_owned(),
                    folded: false
                })
            )
        );
    }
}
