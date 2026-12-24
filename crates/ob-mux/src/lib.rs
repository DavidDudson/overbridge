//! The terminal multiplexer for overbridge.
//!
//! Only this crate knows tmux's command line and output formats. Every call goes through an injected [`Exec`], so
//! tests assert the exact argv and spawn count without a session. `layout` is a tab as data and its tmux commands,
//! `widths` the pure width and height plan.

pub mod conf;
pub mod config;
pub mod exec;
pub mod layout;
pub mod script;
pub mod tmux;
pub mod view;
pub mod widths;

pub use exec::Exec;
pub use layout::{PaneSpec, TabFocus, TabSpec};
pub use tmux::{Direction, Mux, MuxPane, MuxResult, NewPane, TabLayout};
