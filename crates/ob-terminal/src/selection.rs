/// Row zero is the top visible line, whatever the scroll position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellPoint {
    pub row: usize,
    pub column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionKind {
    /// Cell to cell, wrapping across lines (a drag).
    Simple,
    /// A double click.
    Word,
    /// A triple click.
    Line,
    /// A rectangle (a drag with the block modifier).
    Block,
}

/// The half decides whether the cell is in the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellSide {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Highlight {
    pub row: usize,
    pub start_column: usize,
    /// Exclusive.
    pub end_column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollBy {
    /// Positive toward older output, negative toward the live screen.
    Lines(i32),
    PageUp,
    PageDown,
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scrollback {
    /// Lines back from the live screen; zero when following output.
    pub offset: usize,
    pub history: usize,
}

/// Grid lines as the emulator stores them (zero is the top of the live screen, negative is history) and columns,
/// inclusive end; `offset` is how far the viewport is scrolled back.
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
