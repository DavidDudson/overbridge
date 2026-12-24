//! Only this crate knows tmux's command line and output formats. Every call goes through an injected [`Exec`], so tests assert
//! exact argv and spawn count without a session.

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
