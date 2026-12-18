//! The GPUI side of the GUI diff pane (#1077, #605): rows of an `ob-gui-diff` state drawn as elements.

mod keys;
mod rows;

pub use keys::{Command, Effect, apply, command};
pub use rows::{Cell, RowView, Segment, Tone, row_view};
