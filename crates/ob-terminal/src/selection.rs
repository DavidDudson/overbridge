//! Selection, copy and scrolling vocabulary the host speaks, in viewport cells.

/// A cell of the viewport: row zero is the top visible line, whatever the scroll position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellPoint {
    /// Row, from zero.
    pub row: usize,
    /// Column, from zero.
    pub column: usize,
}

/// How a selection grows as the pointer moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionKind {
    /// Cell to cell, wrapping across lines (a drag).
    Simple,
    /// Whole words (a double click).
    Word,
    /// Whole lines (a triple click).
    Line,
    /// A rectangle (a drag with the block modifier).
    Block,
}

/// Which half of a cell the pointer is over; the half decides whether the cell is in the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellSide {
    /// The left half.
    Left,
    /// The right half.
    Right,
}

/// Selected cells of one viewport row, for the renderer to paint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Highlight {
    /// Row in the viewport.
    pub row: usize,
    /// First selected column.
    pub start_column: usize,
    /// One past the last selected column.
    pub end_column: usize,
}

/// A scroll request on the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollBy {
    /// Lines toward older output when positive, toward the live screen when negative.
    Lines(i32),
    /// One screen toward older output.
    PageUp,
    /// One screen toward the live screen.
    PageDown,
    /// The oldest line.
    Top,
    /// The live screen.
    Bottom,
}

/// Where the viewport sits in the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scrollback {
    /// Lines scrolled back from the live screen; zero when following output.
    pub offset: usize,
    /// Lines of history held above the live screen.
    pub history: usize,
}

/// The selected span of each viewport row, from a selection given as grid lines and columns (inclusive end).
///
/// `start_line` and `end_line` are grid lines (zero is the top of the live screen, negative is history), as the
/// emulator stores them; `offset` is how far the viewport is scrolled back.
pub(crate) struct Range {
    pub start_line: i32,
    pub start_column: usize,
    pub end_line: i32,
    pub end_column: usize,
    pub block: bool,
}

pub(crate) fn highlights(
    range: &Range,
    offset: usize,
    rows: usize,
    columns: usize,
) -> Vec<Highlight> {
    let shift = i32::try_from(offset).unwrap_or(i32::MAX);
    (0..rows)
        .filter_map(|row| {
            let line = i32::try_from(row).ok()?.checked_sub(shift)?;
            if line < range.start_line || line > range.end_line {
                return None;
            }
            let (start, end) = if range.block {
                (
                    range.start_column.min(range.end_column),
                    range.start_column.max(range.end_column),
                )
            } else {
                let start = if line == range.start_line {
                    range.start_column
                } else {
                    0
                };
                let end = if line == range.end_line {
                    range.end_column
                } else {
                    columns.saturating_sub(1)
                };
                (start, end)
            };
            let end_column = end.saturating_add(1).min(columns);
            (start < end_column).then_some(Highlight {
                row,
                start_column: start,
                end_column,
            })
        })
        .collect()
}
