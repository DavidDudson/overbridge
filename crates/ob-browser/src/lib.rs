//! The workspace's browser: launched, driven over CDP and streamed to a pane.
//!
//! Pure and toolkit-free: [`BrowserConfig`] says when a browser opens and how long it may sit hidden, and [`Host`] turns events into the one effect the caller runs.

mod adapter;
mod bridge;
mod cdp;
mod child;
mod compositor;
mod config;
mod detect;
mod driver;
mod emulation;
mod geometry;
mod hold;
mod holder;
mod host;
mod input;
mod launch;
mod macos;
mod mux;
mod pane;
mod pick;
mod runner;
mod screencast;
mod session;
mod steps;
mod sway;
mod xdotool;

pub use adapter::Adapter;
pub use bridge::{Bridge, Drive, Pumped, Step};
pub use cdp::{DecodeError, Decoder, MAX_MESSAGE_BYTES, Message, encode, encode_in};
pub use child::ChildProcess;
pub use compositor::{Compositor, CompositorError, CompositorSurface, Hyprland, Runner};
pub use config::{
    BrowserConfig, BrowserMode, ConfigError, DEFAULT_IDLE_CLOSE_MINUTES, ProfileScope,
};
pub use detect::{Missing, Session, detect};
pub use driver::{Driver, Process, ProcessError, Surface};
pub use emulation::{Emulation, MAX_SIDE, Preset, Side, clear_requests};
pub use geometry::{CellSize, PaneCells, Rect, pane_rect};
pub use hold::{
    DRIVING_QUIET, Hub, Shared, bind, connect, guard_requests, private_folder, serve, socket_dir,
    socket_path, user_socket_dir,
};
pub use holder::{Holder, StartError};
pub use host::{Effect, Event, Host, LAUNCH_TIMEOUT_MS, Phase};
pub use input::{
    Button, KeyEvent, KeyKind, Modifiers, MouseEvent, MouseKind, Request, Viewport, cast_request,
    copy_request, key_request, mouse_request, normalize_url, paste_request,
};
pub use launch::{BROWSER_TMPDIR, Cdp, Launch, NameError, args, profile_dir, window_class};
pub use macos::Osascript;
pub use pane::{BrowserPane, BrowserView, Frame};
pub use pick::{Answer, Area, Element, Probed, Query, Target};
pub use runner::{CommandRunner, DEFAULT_RUNNER_LIMIT_MS};
pub use screencast::{CastCommand, CastEvent, Screencast, ScreencastConfig};
pub use session::{CdpSession, SessionError};
pub use sway::Swaymsg;
pub use xdotool::Xdotool;
