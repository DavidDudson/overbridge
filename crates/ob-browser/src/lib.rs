//! The browser panel that takes the diff slot when an app launches.
//!
//! Pure and toolkit-free: [`BrowserConfig`] says when a browser opens and how long it may sit hidden, and
//! [`Host`] is the state machine that turns events (app ready, show, hide, tick, crash) into the one effect the
//! caller runs (launch, reveal, conceal, terminate). Nothing here spawns a process or reads a clock, so the
//! lifecycle is tested without a browser.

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
mod host;
mod input;
mod launch;
mod macos;
mod pane;
mod runner;
mod screencast;
mod session;
mod slot;
mod sway;
mod xdotool;

pub use adapter::Adapter;
pub use bridge::{Bridge, Pumped};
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
pub use hold::{Shared, bind, guard_requests, serve, socket_dir, socket_path, user_socket_dir};
pub use host::{Effect, Event, Host, LAUNCH_TIMEOUT_MS, Phase};
pub use input::{
    Button, KeyEvent, KeyKind, Modifiers, MouseEvent, MouseKind, Request, Viewport, cast_request,
    copy_request, key_request, mouse_request, normalize_url, paste_request,
};
pub use launch::{BROWSER_TMPDIR, Cdp, Launch, NameError, args, profile_dir, window_class};
pub use macos::Osascript;
pub use pane::{BrowserPane, BrowserView, Frame};
pub use runner::{CommandRunner, DEFAULT_RUNNER_LIMIT_MS};
pub use screencast::{CastCommand, CastEvent, Screencast, ScreencastConfig};
pub use session::{CdpSession, SessionError};
pub use slot::{Backing, DiffSlot, Occupant, SlotAction, TOGGLE_COMMAND};
pub use sway::Swaymsg;
pub use xdotool::Xdotool;
