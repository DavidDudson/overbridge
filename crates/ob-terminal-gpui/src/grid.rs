//! Cell geometry: how many cells a pane holds, and which cell a pixel is in.

use ob_terminal::{CellPoint, CellSide};

/// The size of one cell in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Width of a cell.
    pub cell_width: f32,
    /// Height of a row.
    pub cell_height: f32,
}

/// How many whole `step`s fit in `total`, at most `limit`.
fn whole_steps(total: f32, step: f32, limit: u16) -> u16 {
    if step <= 0.0 || total < step {
        return 0;
    }
    let (mut low, mut high) = (0_u16, limit);
    while low < high {
        let middle = low.saturating_add(high.saturating_sub(low).saturating_add(1) / 2);
        if f32::from(middle) * step <= total {
            low = middle;
        } else {
            high = middle.saturating_sub(1);
        }
    }
    low
}

impl Metrics {
    /// Columns and rows that fit a pane of this size, at least one each.
    #[must_use]
    pub fn grid(&self, width: f32, height: f32) -> (u16, u16) {
        (
            whole_steps(width, self.cell_width, u16::MAX).max(1),
            whole_steps(height, self.cell_height, u16::MAX).max(1),
        )
    }

    /// The cell under a point of the pane (pixels from its top left corner), clamped to the grid, and the half of
    /// the cell the point is in.
    #[must_use]
    pub fn cell_at(
        &self,
        left: f32,
        top: f32,
        columns: usize,
        rows: usize,
    ) -> (CellPoint, CellSide) {
        let column_floor = whole_steps(left.max(0.0), self.cell_width, u16::MAX);
        let column = usize::from(column_floor);
        let row = usize::from(whole_steps(top.max(0.0), self.cell_height, u16::MAX));
        let into_cell = (-f32::from(column_floor)).mul_add(self.cell_width, left.max(0.0));
        let side = if into_cell * 2.0 < self.cell_width {
            CellSide::Left
        } else {
            CellSide::Right
        };
        (
            CellPoint {
                row: row.min(rows.saturating_sub(1)),
                column: column.min(columns.saturating_sub(1)),
            },
            side,
        )
    }

    /// Whole rows a vertical scroll of `delta` pixels moves, positive for down; any scroll moves at least one.
    #[must_use]
    pub fn lines_of(&self, delta: f32) -> i32 {
        let rows = i32::from(whole_steps(delta.abs(), self.cell_height, 1_000)).max(1);
        if delta < 0.0 {
            rows.saturating_neg()
        } else if delta > 0.0 {
            rows
        } else {
            0
        }
    }
}

/// How many cells a glyph of this natural width takes, at least one: a wide character's fallback glyph is about
/// two cells wide, a symbol's about one.
#[must_use]
pub fn advance_cells(natural_width: f32, cell_width: f32) -> usize {
    if cell_width <= 0.0 {
        return 1;
    }
    usize::from(whole_steps(
        natural_width + cell_width / 2.0,
        cell_width,
        64,
    ))
    .max(1)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const METRICS: Metrics = Metrics {
        cell_width: 8.0,
        cell_height: 16.0,
    };

    #[test]
    fn a_pane_holds_the_whole_cells_that_fit() {
        let cases = [
            ((800.0, 480.0), (100, 30)),
            ((807.9, 495.0), (100, 30)),
            ((3.0, 3.0), (1, 1)),
            ((0.0, 0.0), (1, 1)),
        ];
        for ((width, height), expected) in cases {
            assert_eq!(METRICS.grid(width, height), expected, "{width}x{height}");
        }
    }

    #[test]
    fn a_point_is_the_cell_and_half_it_is_in() {
        let cases = [
            ((0.0, 0.0), (0, 0, CellSide::Left)),
            ((3.9, 15.9), (0, 0, CellSide::Left)),
            ((4.0, 16.0), (0, 1, CellSide::Right)),
            ((20.0, 40.0), (2, 2, CellSide::Right)),
            ((-5.0, -5.0), (0, 0, CellSide::Left)),
            ((9_000.0, 9_000.0), (9, 4, CellSide::Left)),
        ];
        for ((left, top), (column, row, side)) in cases {
            assert_eq!(
                METRICS.cell_at(left, top, 10, 5),
                (CellPoint { row, column }, side),
                "{left},{top}"
            );
        }
    }

    #[test]
    fn a_scroll_moves_whole_rows_and_at_least_one() {
        let cases = [(0.0, 0), (3.0, 1), (-3.0, -1), (48.0, 3), (-40.0, -2)];
        for (delta, expected) in cases {
            assert_eq!(METRICS.lines_of(delta), expected, "{delta}");
        }
    }

    #[test]
    fn a_glyph_takes_the_nearest_whole_number_of_cells() {
        let cases = [
            (8.0, 1),
            (5.0, 1),
            (11.0, 1),
            (13.0, 2),
            (16.0, 2),
            (0.0, 1),
            (24.0, 3),
        ];
        for (natural, expected) in cases {
            assert_eq!(advance_cells(natural, 8.0), expected, "{natural}");
        }
    }
}
