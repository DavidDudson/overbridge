//! The Tickets list's model, with no terminal and no I/O.
//!
//! `rank` orders the cached rows, `filter` narrows and describes them, `table` and `columns` sort them and mark the header,
//! and `look` picks each row's glyph. The pane that draws and drives them is `ob-worklist-cmd`.

mod columns;
mod filter;
mod frozen;
mod look;
mod rank;

pub use columns::{
    Resorted, SORT_COLUMNS, SortKey, WORK_COLUMNS, epic_cell, next_work_sort, ready_label,
    resort_tickets, row_key,
};
pub use filter::{detail_lines, filter_ranked, matches_filter};
pub use frozen::{FROZEN_CHROME, FrozenRow, FrozenView, age, frozen_rows, render_frozen};
pub use look::{Glyph, status_glyph, work_animated};
pub use ob_table::{
    Cell, Column, Kind, SortState, keep_selected, mark_cell, sort_rows, sort_title,
};
pub use rank::{Class, ClassKey, Ranked, class_key, frees, key_of, rank, row_repos};
