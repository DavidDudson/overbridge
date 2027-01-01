//! `rows` and `keys` take no window and carry the tests; `pane` only builds elements. The pane never polls and holds no timer: it redraws only on a key, resize, scroll or new files from the shell.

mod keys;
mod pane;
mod rows;
mod syntax;

pub use keys::{Command, Effect, Event, OpenIn, SCOPES, apply, command, next_scope, scope_label};
pub use ob_diffview::{HunkId, Mode};
pub use ob_gui_diff::{DiffPrefs, Highlight, Seen, Signatures, Viewed};
pub use pane::{DiffConfig, DiffPane, FileKey, OnPick, Pick, RowMenu, RowTarget};
pub use rows::{Cell, Flag, HiddenFile, RowView, Segment, Tone, row_view};
pub use syntax::Syntax;
