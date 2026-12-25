//! The Tickets list's model, with no terminal and no I/O.

mod columns;
mod filter;
mod frozen;
mod look;
mod rank;

pub use columns::{
    Resorted, SORT_COLUMNS, SortKey, WORK_COLUMNS, epic_cell, next_work_sort, ready_label,
    resort_tickets, row_key,
};
pub use filter::{detail_lines, filter_ranked, matches_filter, matches_row};
pub use frozen::{FROZEN_CHROME, FrozenRow, FrozenView, age, frozen_rows, render_frozen};
pub use look::{Glyph, status_glyph, work_animated};
pub use ob_table::{
    Cell, Column, Kind, SortState, keep_selected, mark_cell, sort_rows, sort_title,
};
pub use rank::{
    Class, ClassKey, Ranked, Wait, class_key, frees, key_of, rank, row_priority, row_repos,
};
