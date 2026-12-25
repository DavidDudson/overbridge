//! A place in the diff that survives a rebuild of the layout: a fold or a mode change moves rows, not lines.

use ob_diffview::{HunkId, Row};

/// What the cursor stands on, in terms the next layout can find again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Anchor {
    File(usize),
    /// A note row, by file and note.
    Note(usize, usize),
    /// A row of the findings section above the files.
    Loose(Option<usize>),
    Hidden(Option<usize>),
    Hunk(HunkId),
    Line(HunkId, usize),
}

/// The hunk a row belongs to; a file header has none.
#[must_use]
pub(crate) const fn hunk_of(row: &Row) -> Option<HunkId> {
    match row {
        Row::File { .. } | Row::Note { .. } | Row::Loose { .. } | Row::Hidden { .. } => None,
        Row::Hunk { id, .. }
        | Row::Context { id, .. }
        | Row::Removed { id, .. }
        | Row::Added { id, .. }
        | Row::Gap { id, .. }
        | Row::Pair { id, .. } => Some(*id),
    }
}

/// The anchor of a row. A split pair stands on its added line, or on its removed line when it has none.
#[must_use]
pub(crate) const fn anchor_of(row: &Row) -> Anchor {
    match row {
        Row::File { file } => Anchor::File(*file),
        Row::Note { file, note } => Anchor::Note(*file, *note),
        Row::Loose { note } => Anchor::Loose(*note),
        Row::Hidden { file } => Anchor::Hidden(*file),
        Row::Hunk { id, .. } | Row::Gap { id, .. } => Anchor::Hunk(*id),
        Row::Context { id, line, .. } | Row::Removed { id, line } | Row::Added { id, line } => {
            Anchor::Line(*id, *line)
        }
        Row::Pair { id, removed, added } => match (added, removed) {
            (Some(line), _) | (None, Some(line)) => Anchor::Line(*id, *line),
            (None, None) => Anchor::Hunk(*id),
        },
    }
}

fn holds(row: &Row, anchor: Anchor) -> bool {
    match (anchor, row) {
        (Anchor::File(file), Row::File { file: have }) => file == *have,
        (
            Anchor::Note(file, note),
            Row::Note {
                file: in_file,
                note: have,
            },
        ) => file == *in_file && note == *have,
        (Anchor::Loose(note), Row::Loose { note: have }) => note == *have,
        (Anchor::Hidden(file), Row::Hidden { file: have }) => file == *have,
        (Anchor::Hunk(id), Row::Hunk { id: have, .. }) => id == *have,
        (
            Anchor::Line(id, line),
            Row::Context {
                id: have, line: at, ..
            }
            | Row::Removed { id: have, line: at }
            | Row::Added { id: have, line: at },
        ) => id == *have && line == *at,
        (
            Anchor::Line(id, line),
            Row::Pair {
                id: have,
                removed,
                added,
            },
        ) => id == *have && (*removed == Some(line) || *added == Some(line)),
        _ => false,
    }
}

impl Anchor {
    /// The file it is in; none for a note no file takes.
    pub(crate) const fn file(self) -> Option<usize> {
        match self {
            Self::Line(id, _) | Self::Hunk(id) => Some(id.file),
            Self::Note(file, _) | Self::File(file) => Some(file),
            Self::Hidden(file) => file,
            Self::Loose(_) => None,
        }
    }
}

/// The row of an anchor, or of the hunk header, or of the file header it fell back to when a fold hid its line.
#[must_use]
pub(crate) fn find(rows: &[Row], anchor: Anchor) -> Option<usize> {
    let position = |wanted: Anchor| rows.iter().position(|row| holds(row, wanted));
    position(anchor)
        .or_else(|| match anchor {
            Anchor::Line(id, _) => position(Anchor::Hunk(id)),
            Anchor::Note(file, _) => position(Anchor::File(file)),
            Anchor::File(_) | Anchor::Loose(_) | Anchor::Hidden(_) | Anchor::Hunk(_) => None,
        })
        .or_else(|| match anchor {
            Anchor::Line(id, _) | Anchor::Hunk(id) => position(Anchor::File(id.file)),
            Anchor::File(_) | Anchor::Note(..) | Anchor::Loose(_) | Anchor::Hidden(_) => None,
        })
}
