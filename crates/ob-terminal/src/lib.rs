//! Terminal model for the GUI panes: pure data, no toolkit, no I/O and no PTY.
//!
//! [`FrameDecoder`] turns the bytes of an `ob-pty` attach stream into [`Frame`]s. [`Screen`] feeds output bytes to
//! `alacritty_terminal` and hands back a [`Snapshot`]: rows of styled [`Run`]s a renderer draws without knowing
//! the emulator. Colours stay symbolic ([`Paint`]) so the theme is the renderer's choice.

mod frame;
mod screen;
mod snapshot;

pub use frame::{DEFAULT_MAX_PAYLOAD, Frame, FrameDecoder, FrameError, TAG_EXIT, TAG_OUTPUT};
pub use screen::{Notice, Screen, ScreenConfig};
pub use snapshot::{Cursor, CursorShape, Intensity, Paint, Run, Snapshot, Style};
