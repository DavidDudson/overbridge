//! The contract between the GUI shell and its panes. No toolkit, window system or I/O: a toolkit change touches only `ob-gui` and the panes' render functions.

mod armada;
mod ci;
pub mod control_ids;
mod fuzzy;
mod geometry;
mod header;
mod highlight;
mod history;
mod hold;
mod keys;
mod layout;
pub mod metrics;
mod palette;
mod pane;
mod resource;
mod search;
mod steps;
mod theme;
mod workspaces;
pub use armada::ArmadaHead;

pub use ci::{
    CiMark, CiState, ClaimJobs, Finish, Folds, HeaderJob, JobGroup, JobState, finish, job_groups,
    passed_words,
};
pub use fuzzy::Query;
pub use geometry::{Axis, Direction, PaneId, Rect};
pub use header::{
    Header, HeaderCard, HeaderChecks, HeaderLayer, HeaderPr, HeaderRepo, PrState, Reviewer,
};
pub use highlight::Colour;
pub use hold::{HoldFace, HoldKind, HoldWait};
pub use keys::{Action, WORKSPACE_LIST, action_of, key_name, resolve};
pub use layout::{Layout, LayoutError};
pub use palette::{Command, Target, action_commands};
pub use pane::{Key, KeyOutcome, Modifiers, Pane, Size};
pub use resource::Resource;
pub use search::{Content, Hit, Kind, Secondary, Section, sections};
pub use steps::{StepCheck, StepList, StepMark, StepResult, StepRow};
pub use theme::{ContrastCheck, Rgb, SERIES_COUNT, Shadow, Theme, ThemeError, Token};
pub use workspaces::{
    Activity, Card, CheckResult, Ci, Claim, ContextUse, Face, LastTurn, LimitRisk, LimitWindow,
    Listing, MainCheck, MainCi, MainState, Priority, Progress, Row, ServerFacts, StateLook, Step,
    Tallies, TaskTally, Workspaces,
};
