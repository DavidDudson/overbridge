//! overbridge top: the task panel's buttons, their layout and paint, and what a press does. Pure: no clock, no terminal, no files.

mod act;
mod buttons;
mod layout;
mod look;
mod model;

pub use act::{Act, CLEANUP_ARM_MS, CleanupPress, activate, open_target, press_cleanup};
pub use buttons::{Action, Button, Pane, PrChange, apply_optimistic, button_url, buttons};
pub use layout::{Frame, Placed, Rule, cell_text, hit, layout_top, paint_top, top_rows_needed};
pub use model::{
    App, AppStatus, Custom, Ide, Item, Layer, Link, Pr, PrTarget, Reviewer, ReviewerState,
    Side, Snapshot, Status,
};
