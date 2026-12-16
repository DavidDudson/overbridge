//! The terminal multiplexer for overbridge. Ports the tmux half of `src/mux.ts` and all of `src/mux-view.ts`.
//!
//! Only this crate knows tmux's command line and output formats. Every call goes through an injected [`Exec`], so
//! tests assert the exact argv and the number of spawns without a session. `layout` is a tab as data and its
//! tmux commands (`src/tmux-layout.ts`), `widths` the pure width and height plan (`src/pane-widths.ts`).

pub mod exec;
pub mod layout;
pub mod tmux;
pub mod view;
pub mod widths;

pub use exec::{Exec, ExecResult, SystemExec};
pub use layout::{PaneSpec, TabFocus, TabSpec};
pub use tmux::{Direction, Mux, MuxPane, MuxResult, NewPane, TabLayout, TmuxMux, TmuxOptions};
pub use view::{MuxView, read_view};
