//! The terminal multiplexer for overbridge. Ports the tmux half of `src/mux.ts` and all of `src/mux-view.ts`.
//!
//! Only this crate knows tmux's command line and output formats. Every call goes through an injected [`Exec`], so
//! tests assert the exact argv and the number of spawns without a session. Not ported yet: `open_tab` and the
//! `fit_*` passes, which need `src/tmux-layout.ts` and `src/pane-widths.ts` first.

pub mod exec;
pub mod tmux;
pub mod view;

pub use exec::{Exec, ExecResult, SystemExec};
pub use tmux::{Direction, Mux, MuxPane, MuxResult, NewPane, TmuxMux, TmuxOptions};
pub use view::{MuxView, read_view};
