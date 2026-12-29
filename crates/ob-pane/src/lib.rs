//! What every terminal pane shares: screen drawing, raw terminal input and the loop that owns the tty.
//!
//! [`run`] repaints only a changed frame and restores the terminal however the loop ends.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod input;
mod screen;
mod tty;

pub use input::{Input, decode, decode_typed};
pub use screen::{ENTER_SCREEN, LEAVE_SCREEN, box_bottom, box_divider, box_row, box_top, frame};
pub use tty::{Flow, Pane, Size, Waker, Wakes, run, run_woken, wakes};
