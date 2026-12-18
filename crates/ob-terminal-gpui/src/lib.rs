//! The GPUI side of the GUI terminal pane: colours, keys and cell geometry in terms of GPUI, over the toolkit-free
//! `ob-terminal`. It links GPUI, so it builds apart from the rest of the workspace like `ob-gui`.

mod boxdraw;
mod grid;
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
