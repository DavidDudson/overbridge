//! A mouse selection in screen cells: which cells it covers, how it is painted, and the plain text it copies, as the
//! selection functions of `src/diff-viewer.ts`.

use super::term::{ESC, walk_cells};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Cell {
    pub(super) col: usize,
    pub(super) row: usize,
}

/// A mouse selection in screen cells; `from` is where the button went down, `to` where it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Selection {
    pub(super) from: Cell,
    pub(super) to: Cell,
}

/// The columns of a screen row the selection covers, as a half-open range (None end: to the end of the row); None outside it.
pub(super) fn selected_cols(
    selection: Option<&Selection>,
    row: usize,
) -> Option<(usize, Option<usize>)> {
    let sel = selection?;
    let forward =
        sel.from.row < sel.to.row || (sel.from.row == sel.to.row && sel.from.col <= sel.to.col);
    let (first, last) = if forward {
        (sel.from, sel.to)
    } else {
        (sel.to, sel.from)
    };

    if row < first.row || row > last.row {
        return None;
    }

    Some((
        if row == first.row { first.col } else { 0 },
        (row == last.row).then(|| last.col.saturating_add(1)),
    ))
}

fn covers(col: usize, from: usize, to: Option<usize>) -> bool {
    col >= from && to.is_none_or(|end| col < end)
}

/// The text with the cells in the range inverted.
pub(super) fn paint_selection(text: &str, from: usize, to: Option<usize>) -> String {
    let mut out = String::new();

    walk_cells(text, |piece, is_char, col, _width| {
        if is_char && covers(col, from, to) {
            out.push(ESC);
            out.push_str("[7m");
            out.push_str(piece);
            out.push(ESC);
            out.push_str("[27m");
        } else {
            out.push_str(piece);
        }
    });

    out
}

/// The plain text of the cells in the range, without colours and trailing blanks.
pub(super) fn plain_cols(text: &str, from: usize, to: Option<usize>) -> String {
    let mut out = String::new();

    walk_cells(text, |piece, is_char, col, _width| {
        if is_char && covers(col, from, to) {
            out.push_str(piece);
        }
    });

    out.trim_end().to_owned()
}

/// The columns moved left by the offset (the list column), so they index the right column's own text.
pub(super) fn shift_cols(cols: (usize, Option<usize>), offset: usize) -> (usize, Option<usize>) {
    (
        cols.0.saturating_sub(offset),
        cols.1.map(|end| end.saturating_sub(offset)),
    )
}

/// The plain text under the selection: each row's covered cells of the right column, rows joined by newlines.
pub(super) fn selected_text(rows: &[String], sel: &Selection, offset: usize) -> String {
    let first = sel.from.row.min(sel.to.row);
    let last = sel.from.row.max(sel.to.row);
    let lines: Vec<String> = (first..=last)
        .filter_map(|row| {
            let (from, to) = shift_cols(selected_cols(Some(sel), row)?, offset);

            Some(plain_cols(
                rows.get(row).map_or("", String::as_str),
                from,
                to,
            ))
        })
        .collect();

    lines.join("\n").trim_end().to_owned()
}
