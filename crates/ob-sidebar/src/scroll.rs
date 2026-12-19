//! Scrolling and the rows the frames leave for the list (`src/sidebar.ts`).

use crate::entry::{Entry, Section};

/// Rows above the workspace list (the top border).
const CHROME_TOP: usize = 1;
/// Rows below it (divider, two limit rows, bottom border).
const CHROME_BOTTOM: usize = 4;
/// Rows the Orchestration frame's two borders take.
const PINNED_BORDERS: usize = 2;

/// How many leading entries sit in the Orchestration frame, which never scrolls.
#[must_use]
pub fn pinned_count(list: &[Entry]) -> usize {
    list.iter()
        .filter(|entry| entry.section == Section::Orchestration)
        .count()
}

/// Rows the Orchestration frame takes: its two borders and its cards, or none when it is empty.
#[must_use]
pub fn pinned_rows_for(heights: &[usize], pinned: usize) -> usize {
    if pinned == 0 {
        return 0;
    }

    PINNED_BORDERS.saturating_add(heights.iter().take(pinned).sum::<usize>())
}

/// Rows between the Workspaces frame's top border and its divider, for a pane `height` rows tall, after the Orchestration
/// frame, the footer rows and the rows of the help panel.
#[must_use]
pub fn body_rows_for(
    height: usize,
    pinned_rows: usize,
    footer_rows: usize,
    help_rows: usize,
) -> usize {
    height
        .saturating_sub(
            pinned_rows
                .saturating_add(CHROME_TOP)
                .saturating_add(CHROME_BOTTOM)
                .saturating_add(footer_rows)
                .saturating_add(help_rows),
        )
        .max(1)
}

fn span(heights: &[usize], from: usize, to: usize) -> usize {
    heights
        .iter()
        .skip(from)
        .take(to.saturating_sub(from))
        .sum()
}

/// The scroll offset closest to `offset` that shows entry `selected`, given each entry's row `heights`.
#[must_use]
pub fn scroll_for(selected: usize, offset: usize, heights: &[usize], rows: usize) -> usize {
    if selected < offset {
        return selected;
    }

    let mut start = offset;

    while start < selected && span(heights, start, selected.saturating_add(1)) > rows {
        start = start.saturating_add(1);
    }

    start
}

/// Pull `offset` back so the list never leaves blank rows below it while earlier entries are hidden.
#[must_use]
pub fn clamp_scroll(offset: usize, heights: &[usize], rows: usize) -> usize {
    let mut start = heights
        .len()
        .checked_sub(1)
        .map_or(0, |last| offset.min(last));

    while let Some(earlier) = start.checked_sub(1) {
        if span(heights, earlier, heights.len()) > rows {
            break;
        }
        start = earlier;
    }

    start
}
