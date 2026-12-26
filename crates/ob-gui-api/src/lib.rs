//! The contract between the GUI shell and its panes. No toolkit, window system or I/O: a toolkit change touches only `ob-gui` and the panes' render functions.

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
pub use header::{
    Header, HeaderCard, HeaderChecks, HeaderLayer, HeaderPr, HeaderRepo, PrState, Reviewer,
};
pub use keys::{Action, WORKSPACE_LIST, action_of, key_name, resolve};
pub use layout::{Layout, LayoutError};
pub use notices::{Notice, NoticeKind, Notices, Posted};
pub use palette::{Command, Target, action_commands};
pub use pane::{Key, KeyOutcome, Modifiers, Pane, Size};
pub use theme::{ContrastCheck, Rgb, Shadow, Theme, ThemeError, Token};
pub use workspaces::{
    Activity, Card, CheckResult, Ci, Claim, ContextUse, Face, LastTurn, LimitRisk, LimitWindow,
    MainCheck, MainCi, MainState, Priority, Progress, Row, ServerFacts, Step, Workspaces,
};
