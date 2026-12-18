//! Terminal model for the GUI panes: pure data, no toolkit, no I/O and no PTY.
//!
//! [`FrameDecoder`] turns the bytes of an `ob-pty` attach stream into [`Frame`]s. [`Screen`] feeds output bytes to
//! `alacritty_terminal` and hands back a [`Snapshot`]: rows of styled [`Run`]s a renderer draws without knowing
//! the emulator. Colours stay symbolic ([`Paint`]) so the theme is the renderer's choice. [`encode_key`],
//! [`encode_mouse`], [`encode_paste`] and [`encode_focus`] turn input into the bytes a program reads, given the
//! [`InputModes`] the screen reports.

#[cfg(unix)]
mod client;
mod editor;
mod frame;
mod key;
mod modes;
mod mouse;
mod paste;
mod screen;
mod selection;
#[cfg(unix)]
mod session;
mod snapshot;

#[cfg(unix)]
pub use client::{Attachment, ClientConfig, ExitInfo, PtydClient, SessionError, SpawnRequest};
pub use editor::{EditorSetup, NoEditor, editor_argv, editor_request};
pub use frame::{DEFAULT_MAX_PAYLOAD, Frame, FrameDecoder, FrameError, TAG_EXIT, TAG_OUTPUT};
pub use key::{Key, KeyEvent, KeyKind, Modifiers, encode_key};
pub use modes::{InputModes, KittyFlags, MouseEncoding, MouseTracking, Wheel};
pub use mouse::{
    MouseButton, MouseEvent, MouseKind, WheelDirection, encode_mouse, encode_wheel_arrows,
};
pub use paste::{encode_focus, encode_paste};
pub use screen::{ClipboardTarget, ColorQuery, Notice, Screen, ScreenConfig};
pub use selection::{CellPoint, CellSide, Highlight, ScrollBy, Scrollback, SelectionKind};
#[cfg(unix)]
pub use session::{Pumped, Session};
pub use snapshot::{Cursor, CursorShape, Intensity, Paint, Run, Snapshot, Style};
