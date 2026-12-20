//! What every terminal pane shares: the screen (frame and box drawing of `src/term.ts`), the input a raw terminal sends (`decodeInput`) and the
//! loop that owns the tty (`src/pane-paint.ts`, the pane loops).
//!
//! A pane is a [`Pane`]: it draws rows, takes keys and ticks. [`run`] puts the terminal in raw mode on the alternate screen, repaints when a
//! frame changed and puts the terminal back, whatever ends the loop.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod input;
mod screen;
mod tty;

pub use input::{Input, decode};
pub use screen::{ENTER_SCREEN, LEAVE_SCREEN, box_bottom, box_divider, box_row, box_top, frame};
pub use tty::{Flow, Pane, Size, Waker, Wakes, run, run_woken, wakes};
