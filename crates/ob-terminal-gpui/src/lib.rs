//! GPUI side of the terminal pane over the toolkit-free `ob-terminal`. Links GPUI, so it builds apart from the
//! workspace like `ob-gui`.

mod boxdraw;
mod cursor;
mod grid;
mod hint;
mod incoming;
mod keys;
mod palette;
mod pane;
mod route;
mod view;

pub use grid::{Metrics, advance_cells};
pub use keys::key_event;
pub use palette::Palette;
pub use pane::{PaneConfig, PaneKind, TerminalPane, editor_session_id, session_id, shell_request};
pub use view::{PointerPhase, TerminalConfig, TerminalEvent, TerminalView};
