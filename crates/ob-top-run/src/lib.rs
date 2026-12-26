//! The top pane on this machine: its snapshot, `top run`, the pane's host and the routes that reach them.

mod explore_panel;
mod host;
mod io;
mod limits;
mod panel;
mod press;
mod read;
mod run;
mod snapshot;
mod task;
mod top_run;
mod usage;
mod wake;

pub use host::{Remove, Serve};
pub use io::RunIo;
pub use read::{Cleanable, Sample, System, Tops, read_cache, workspace_scope};
pub use run::run;
pub use snapshot::{
    AppRead, ButtonSpec, ButtonState, Cache, Claim, CustomButton, EditorEnv, Extras, Reads, RepoAt,
    RepoRead, Scope, custom_button_for, snapshot,
};
pub use top_run::{ButtonRun, Detached, Starter, run_button};
pub use usage::{MAX_AGE_MS, Usage, fresh, parse_usage, usage_title};

/// A word after `top` (`refresh`, `press`, `sweep`) is another command's; `run` leaves it to that command.
pub const ROUTES: &[&[&str]] = &[
    &["top"],
    &["top", "run"],
    &["top", "menu"],
    &["explore", "panel"],
];
