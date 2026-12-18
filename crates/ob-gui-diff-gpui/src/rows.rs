//! What a row of the diff draws: line numbers, tone and the text cut into plain and emphasised segments. Pure, so
//! the element only maps these to colours and divs.

use ob_diff::{DiffLine, FileDiff, FileStatus, LineKind};
use ob_diffview::{HunkId, Mode, Row, Span, SpanCache, line_of};

/// A piece of a line; `changed` marks the words the word diff found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// The text of the piece.
    pub text: String,
    /// Whether the word diff marked it changed.
    pub changed: bool,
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
    /// A file header.
    File {
        /// Path, with the old path for a rename and the status for an added, deleted or binary file.
        label: String,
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
    }]
}

fn cut(text: &str, spans: &[Span]) -> Vec<Segment> {
    let segments: Vec<Segment> = spans
        .iter()
        .filter_map(|span| {
            Some(Segment {
                text: text.get(span.start..span.end)?.to_owned(),
                changed: span.changed,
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

const fn cell(line: &DiffLine, segments: Vec<Segment>) -> Cell {
    Cell {
        number: line.no,
        tone: tone_of(line.kind),
        segments,
    }
}

fn whole(line: &DiffLine) -> Cell {
    cell(line, plain(&line.text))
}

fn file_label(file: &FileDiff) -> String {
    let mut label = if file.status == FileStatus::Renamed {
        format!("{} -> {}", file.old_path, file.path)
    } else {
        file.path.clone()
    };
    match file.status {
        FileStatus::Added | FileStatus::Deleted => {
            label.push_str(" (");
            label.push_str(file.status.as_str());
            label.push(')');
        }
        FileStatus::Modified | FileStatus::Renamed => {}
    }
    if file.binary {
        label.push_str(" (binary)");
    }
    label
}

fn pair(files: &[FileDiff], id: HunkId, sides: (usize, usize), cache: &mut SpanCache) -> RowView {
    let (Some(old), Some(new)) = (line_of(files, id, sides.0), line_of(files, id, sides.1)) else {
        return RowView::Split {
            left: None,
            right: None,
        };
    };
    let (old_spans, new_spans) = cache.pair(&old.text, &new.text);
    RowView::Split {
        left: Some(cell(old, cut(&old.text, old_spans))),
        right: Some(cell(new, cut(&new.text, new_spans))),
    }
}

/// The view of one layout row. `None` when the row points at nothing (a stale layout).
pub fn row_view(
    files: &[FileDiff],
    row: &Row,
    mode: Mode,
    cache: &mut SpanCache,
) -> Option<RowView> {
    Some(match *row {
        Row::File { file } => RowView::File {
            label: file_label(files.get(file)?),
        },
        Row::Hunk { id, folded } => RowView::Hunk {
            header: files.get(id.file)?.hunks.get(id.hunk)?.header.clone(),
            folded,
        },
        Row::Context { id, line, old } => {
            let text = line_of(files, id, line)?;
            let new = whole(text);
            match mode {
                Mode::Inline => RowView::Line {
                    old: Some(old),
                    new: Some(text.no),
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
            let text = line_of(files, id, line)?;
            RowView::Line {
                old: Some(text.no),
                new: None,
                cell: whole(text),
            }
        }
        Row::Added { id, line } => {
            let text = line_of(files, id, line)?;
            RowView::Line {
                old: None,
                new: Some(text.no),
                cell: whole(text),
            }
        }
        Row::Pair {
            id,
            removed: Some(old),
            added: Some(new),
        } => pair(files, id, (old, new), cache),
        Row::Pair { id, removed, added } => RowView::Split {
            left: removed.and_then(|line| Some(whole(line_of(files, id, line)?))),
            right: added.and_then(|line| Some(whole(line_of(files, id, line)?))),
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
        layout
            .window(0, layout.len())
            .iter()
            .filter_map(|row| row_view(&files, row, mode, &mut cache))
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
                RowView::File { .. } | RowView::Hunk { .. } | RowView::Split { .. } => None,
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
    fn headers_name_the_file_and_the_hunk() {
        let rows = views(Mode::Split);
        assert_eq!(
            (rows.first().cloned(), rows.get(1).cloned()),
            (
                Some(RowView::File {
                    label: "a.rs".to_owned()
                }),
                Some(RowView::Hunk {
                    header: "@@ -1,4 +1,4 @@".to_owned(),
                    folded: false
                })
            )
        );
    }
}
