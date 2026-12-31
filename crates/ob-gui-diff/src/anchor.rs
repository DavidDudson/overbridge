//! Survives a layout rebuild: a fold or mode change moves rows, not lines.

use std::collections::HashMap;

use ob_diffview::{HunkId, Row};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Anchor {
    File(usize),
    Note(usize, usize, usize),
    /// In the findings section above the files.
    Loose(Option<usize>, usize),
    Hidden(Option<usize>),
    Why(usize),
    Risk(usize, usize),
    Item(usize, usize),
    Thread(Option<usize>, usize, usize),
    Hunk(HunkId),
    Line(HunkId, usize),
}

/// A file header has none.
#[must_use]
pub(crate) const fn hunk_of(row: &Row) -> Option<HunkId> {
    match row {
        Row::File { .. }
        | Row::Note { .. }
        | Row::Loose { .. }
        | Row::Thread { .. }
        | Row::Hidden { .. }
        | Row::Why { .. }
        | Row::Risk { .. }
        | Row::Item { .. } => None,
        Row::Hunk { id, .. }
        | Row::Context { id, .. }
        | Row::Removed { id, .. }
        | Row::Added { id, .. }
        | Row::Gap { id, .. }
        | Row::Pair { id, .. } => Some(*id),
    }
}

/// A split pair stands on its added line, else its removed line.
#[must_use]
pub(crate) const fn anchor_of(row: &Row) -> Anchor {
    match row {
        Row::File { file } => Anchor::File(*file),
        Row::Note { file, note, part } => Anchor::Note(*file, *note, *part),
        Row::Loose { note, part } => Anchor::Loose(*note, *part),
        Row::Hidden { file } => Anchor::Hidden(*file),
        Row::Why { file } => Anchor::Why(*file),
        Row::Thread { file, thread, part } => Anchor::Thread(*file, *thread, *part),
        Row::Risk { file, risk } => Anchor::Risk(*file, *risk),
        Row::Item { file, item } => Anchor::Item(*file, *item),
        Row::Hunk { id, .. } => Anchor::Hunk(*id),
        Row::Gap { id, from, .. } => Anchor::Line(*id, *from),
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
        (Anchor::File(file), Row::File { file: have })
        | (Anchor::Why(file), Row::Why { file: have }) => file == *have,
        (
            Anchor::Note(file, item, at),
            Row::Note {
                file: in_file,
                note: have,
                part,
            },
        ) => file == *in_file && item == *have && at == *part,
        (
            Anchor::Risk(file, item),
            Row::Risk {
                file: in_file,
                risk: have,
            },
        )
        | (
            Anchor::Item(file, item),
            Row::Item {
                file: in_file,
                item: have,
            },
        ) => file == *in_file && item == *have,
        (Anchor::Loose(note, at), Row::Loose { note: have, part }) => note == *have && at == *part,
        (
            Anchor::Thread(_, thread, part),
            Row::Thread {
                thread: have,
                part: at,
                ..
            },
        ) => thread == *have && part == *at,
        (Anchor::Hidden(file), Row::Hidden { file: have }) => file == *have,
        (Anchor::Hunk(id), Row::Hunk { id: have, .. }) => id == *have,
        (
            Anchor::Line(id, line),
            Row::Gap {
                id: have,
                from,
                lines,
            },
        ) => id == *have && (*from..from.saturating_add(*lines)).contains(&line),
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
    /// None for a note no file takes.
    pub(crate) const fn file(self) -> Option<usize> {
        match self {
            Self::Line(id, _) | Self::Hunk(id) => Some(id.file),
            Self::Note(file, ..)
            | Self::File(file)
            | Self::Why(file)
            | Self::Risk(file, _)
            | Self::Item(file, _) => Some(file),
            Self::Hidden(file) | Self::Thread(file, _, _) => file,
            Self::Loose(..) => None,
        }
    }
}

/// Gives `index` to every line `row` holds that no earlier row did.
fn claim(found: &mut [Option<usize>], wanted: &[(usize, Anchor)], row: &Row, index: usize) {
    for &(at, anchor) in wanted {
        if let Some(slot) = found.get_mut(at)
            && slot.is_none()
            && holds(row, anchor)
        {
            *slot = Some(index);
        }
    }
}

/// [`find`] for many lines at once, in one pass over the rows.
#[must_use]
pub(crate) fn find_lines(rows: &[Row], wanted: &[(HunkId, usize)]) -> Vec<Option<usize>> {
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut asked: HashMap<(usize, usize), Vec<(usize, Anchor)>> = HashMap::new();
    for (at, &(id, line)) in wanted.iter().enumerate() {
        let hunk = asked.entry((id.file, id.hunk)).or_default();
        hunk.push((at, Anchor::Line(id, line)));
    }
    let mut lines = vec![None; wanted.len()];
    let (mut hunks, mut files) = (HashMap::new(), HashMap::new());
    for (index, row) in rows.iter().enumerate() {
        match row {
            Row::File { file } => {
                files.entry(*file).or_insert(index);
            }
            Row::Hunk { id, .. } => {
                hunks.entry((id.file, id.hunk)).or_insert(index);
            }
            Row::Context { id, .. }
            | Row::Removed { id, .. }
            | Row::Added { id, .. }
            | Row::Gap { id, .. }
            | Row::Pair { id, .. } => {
                if let Some(here) = asked.get(&(id.file, id.hunk)) {
                    claim(&mut lines, here, row, index);
                }
            }
            Row::Note { .. }
            | Row::Loose { .. }
            | Row::Thread { .. }
            | Row::Hidden { .. }
            | Row::Why { .. }
            | Row::Risk { .. }
            | Row::Item { .. } => {}
        }
    }
    lines
        .into_iter()
        .zip(wanted)
        .map(|(found, (id, _))| {
            found
                .or_else(|| hunks.get(&(id.file, id.hunk)).copied())
                .or_else(|| files.get(&id.file).copied())
        })
        .collect()
}

/// Falls back to the hunk header, or file header, when a fold hid the line.
#[must_use]
pub(crate) fn find(rows: &[Row], anchor: Anchor) -> Option<usize> {
    let position = |wanted: Anchor| rows.iter().position(|row| holds(row, wanted));
    position(anchor)
        .or_else(|| match anchor {
            Anchor::Line(id, _) => position(Anchor::Hunk(id)),
            Anchor::Note(file, ..) | Anchor::Risk(file, _) | Anchor::Item(file, _) => {
                position(Anchor::File(file))
            }
            Anchor::Why(file) => {
                position(Anchor::Hidden(Some(file))).or_else(|| position(Anchor::File(file)))
            }
            Anchor::Thread(file, thread, _) => {
                position(Anchor::Thread(file, thread, 0)).or_else(|| position(Anchor::File(file?)))
            }
            Anchor::File(_) | Anchor::Loose(..) | Anchor::Hidden(_) | Anchor::Hunk(_) => None,
        })
        .or_else(|| match anchor {
            Anchor::Line(id, _) | Anchor::Hunk(id) => position(Anchor::File(id.file)),
            Anchor::File(_)
            | Anchor::Note(..)
            | Anchor::Risk(..)
            | Anchor::Item(..)
            | Anchor::Loose(..)
            | Anchor::Hidden(_)
            | Anchor::Why(_)
            | Anchor::Thread(..) => None,
        })
}
