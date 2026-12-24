//! What decorators add to a list pane: the record a run wrote, the badges and columns it gives a row, how they fit a width, and when a run is due.
//!
//! Pure; claiming a run and starting its child stay with the caller.

mod badge;
mod due;
mod list;
mod record;

pub use badge::{Badge, Badged, MAX_BADGES, fit_with_badges, painted_badges, plain_badges};
pub use due::{MIN_RUN_GAP_MS, Started, is_due, run_due};
pub use list::{
    FieldColumn, ListDecor, MAX_FIELD_COLUMNS, RowDecor, TitleCell, field_cells, field_columns,
    field_header, list_decor, painted_tail, plain_cell, title_cell,
};
pub use record::{MAX_ERROR_COLS, Record, Row, clean_text, parse_record};
