//! The focused diff's state files, which `diff focus` and `diff panel` write and obd reads.

pub mod diff;
pub mod diff_panel;
pub mod diff_ws;
pub mod node_args;

pub use diff_panel::{Target as PanelTarget, current as current_panel, recorded_edit};
use ob_cmd::{Exit, Io};
