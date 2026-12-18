//! The browser panel that takes the diff slot when an app launches.
//!
//! Pure and toolkit-free: [`BrowserConfig`] says when a browser opens and how long it may sit hidden, and
//! [`Host`] is the state machine that turns events (app ready, show, hide, tick, crash) into the one effect the
//! caller runs (launch, reveal, conceal, terminate). Nothing here spawns a process or reads a clock, so the
//! lifecycle is tested without a browser.

mod cdp;
mod child;
mod compositor;
mod config;
mod driver;
mod geometry;
mod host;
mod launch;
mod sway;

pub use cdp::{DecodeError, Decoder, MAX_MESSAGE_BYTES, Message, encode};
pub use child::ChildProcess;
pub use compositor::{Compositor, CompositorError, CompositorSurface, Hyprland, Runner};
pub use config::{
    BrowserConfig, BrowserMode, ConfigError, DEFAULT_IDLE_CLOSE_MINUTES, ProfileScope,
};
pub use driver::{Driver, Process, ProcessError, Surface};
pub use geometry::{CellSize, PaneCells, Rect, pane_rect};
pub use host::{Effect, Event, Host, LAUNCH_TIMEOUT_MS, Phase};
pub use launch::{BROWSER_TMPDIR, Cdp, Launch, NameError, args, profile_dir, window_class};
pub use sway::Swaymsg;
