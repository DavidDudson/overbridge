//! Terminal model for the GUI panes: pure data, no toolkit, no I/O and no PTY.
//!
//! Colours stay symbolic ([`Paint`]) so the theme is the renderer's choice.

#[cfg(unix)]
mod client;
mod editor;
mod frame;
mod key;
mod links;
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
pub use links::Link;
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
