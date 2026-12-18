//! Where the browser window goes: a tmux pane's cells turned into a pixel rectangle on the screen.

/// A rectangle in screen pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

/// The size of one terminal cell in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellSize {
    pub width: u32,
    pub height: u32,
}

/// A pane's place in the terminal grid, in cells counted from the terminal's top left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneCells {
    pub column: u32,
    pub row: u32,
    pub columns: u32,
    pub rows: u32,
}

fn offset(origin: i32, cells: u32, size: u32) -> i32 {
    let pixels = i32::try_from(cells.saturating_mul(size)).unwrap_or(i32::MAX);

    origin.saturating_add(pixels)
}

/// What is left of `length` pixels after `start` of them are used.
const fn room(length: u32, start: u32) -> u32 {
    length.saturating_sub(start)
}

/// The window rectangle of `pane`, given the terminal window's pixel rectangle `terminal`.
///
/// The result never leaves `terminal`: a pane that runs past its edge is cut, and one that starts outside it is empty.
#[must_use]
pub fn pane_rect(terminal: Rect, cell: CellSize, pane: PaneCells) -> Rect {
    let left = pane.column.saturating_mul(cell.width);
    let top = pane.row.saturating_mul(cell.height);

    Rect {
        left: offset(terminal.left, pane.column, cell.width),
        top: offset(terminal.top, pane.row, cell.height),
        width: pane
            .columns
            .saturating_mul(cell.width)
            .min(room(terminal.width, left)),
        height: pane
            .rows
            .saturating_mul(cell.height)
            .min(room(terminal.height, top)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const TERMINAL: Rect = Rect {
        left: 100,
        top: 50,
        width: 1000,
        height: 600,
    };
    const CELL: CellSize = CellSize {
        width: 10,
        height: 20,
    };

    #[rstest]
    #[case::whole_window((0, 0, 100, 30), (100, 50, 1000, 600))]
    #[case::right_half((50, 0, 50, 30), (600, 50, 500, 600))]
    #[case::inner_pane((10, 5, 20, 10), (200, 150, 200, 200))]
    #[case::runs_past_the_edge((90, 25, 30, 10), (1000, 550, 100, 100))]
    #[case::starts_outside((120, 0, 10, 10), (1300, 50, 0, 200))]
    #[case::empty_pane((5, 5, 0, 0), (150, 150, 0, 0))]
    fn a_pane_becomes_a_rectangle_inside_the_terminal(
        #[case] cells: (u32, u32, u32, u32),
        #[case] want: (i32, i32, u32, u32),
    ) {
        let pane = PaneCells {
            column: cells.0,
            row: cells.1,
            columns: cells.2,
            rows: cells.3,
        };
        let rect = pane_rect(TERMINAL, CELL, pane);

        assert_eq!((rect.left, rect.top, rect.width, rect.height), want);
    }

    #[test]
    fn huge_cell_counts_saturate_instead_of_wrapping() {
        let pane = PaneCells {
            column: u32::MAX,
            row: u32::MAX,
            columns: u32::MAX,
            rows: u32::MAX,
        };
        let rect = pane_rect(TERMINAL, CELL, pane);

        assert_eq!((rect.left, rect.top), (i32::MAX, i32::MAX));
        assert_eq!((rect.width, rect.height), (0, 0));
    }
}
