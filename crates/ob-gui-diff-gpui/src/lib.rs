//! The GPUI side of the GUI diff pane (#1077, #605): rows of an `ob-gui-diff` state drawn as elements.
//!
//! `rows` and `keys` take no window and carry the tests; `pane` is the thin element builder behind
//! `ob_gui_api::Pane`. The pane never polls and holds no timer: it redraws only when the shell hands it a key,
//! a resize, a scroll or new files.

mod keys;
mod pane;
mod rows;
mod syntax;

pub use keys::{Command, Effect, SCOPES, apply, command, next_scope, scope_label};
pub use pane::{DiffConfig, DiffPane, OnPick, Pick};
pub use rows::{Cell, Flag, HiddenFile, RowView, Segment, Tone, row_view};
pub use syntax::{Colour, Syntax};
