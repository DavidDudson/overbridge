//! The contract between the GUI shell and its panes, free of any toolkit and of I/O.
//!
//! A pane crate (terminal, diff, views, browser) implements [`Pane`] for the toolkit's element type; the shell
//! (`ob-gui`) owns a [`Layout`] of [`PaneId`]s, asks it for the [`Rect`] of each pane, and routes keys and focus
//! to the pane. Nothing here names a window system, so a toolkit change touches `ob-gui` and the panes' render
//! functions only.

mod geometry;
mod header;
mod history;
mod keys;
mod layout;
pub mod metrics;
mod notices;
mod palette;
mod pane;
mod theme;
mod workspaces;

pub use geometry::{Axis, Direction, PaneId, Rect};
pub use header::{Header, HeaderChecks, HeaderLayer, HeaderPr, HeaderRepo, Reviewer};
pub use keys::{Action, WORKSPACE_LIST, action_of, key_name, resolve};
pub use layout::{Layout, LayoutError};
pub use notices::{Notice, NoticeKind, Notices, Posted};
pub use palette::{Command, Target, action_commands};
pub use pane::{Key, KeyOutcome, Modifiers, Pane, Size};
pub use theme::{ContrastCheck, Rgb, Shadow, Theme, ThemeError, Token};
pub use workspaces::{
    Activity, Card, Ci, Claim, ContextUse, Face, LastTurn, LimitWindow, Priority, Progress, Row,
    ServerFacts, Step, Workspaces,
};
