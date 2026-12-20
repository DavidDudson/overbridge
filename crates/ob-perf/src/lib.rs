//! The views of the @perf Stats pane. Each view is pure: rows and a screen description in, screen rows out.

mod errors;
mod text;

pub use errors::{
    ERROR_COLUMNS, ERROR_DEFAULT, ERROR_PRESETS, ErrorOp, ErrorRow, ErrorsScreen, list_errors,
    render_errors,
};
