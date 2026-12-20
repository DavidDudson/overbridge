//! The views of the @perf Stats pane. Each view is pure: rows and a screen description in, screen rows out.

mod denials;
mod errors;
mod frame;
mod text;

pub use denials::{
    DENIAL_COLUMNS, DENIAL_DEFAULT, DENIAL_PRESETS, DenialRow, list_denials, render_denials,
};
pub use errors::{
    ERROR_COLUMNS, ERROR_DEFAULT, ERROR_PRESETS, ErrorOp, ErrorRow, ErrorsScreen, list_errors,
    render_errors,
};
pub use frame::{ListCursor, ViewFrame};
