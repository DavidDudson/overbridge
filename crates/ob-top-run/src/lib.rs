//! `top menu` and `top run` on this machine's files and children.

mod limits;
mod read;
mod run;
mod snapshot;
mod top_run;

pub use read::{System, Tops, read_cache, workspace_scope};
pub use run::{RunIo, run};
pub use snapshot::{
    AppRead, ButtonSpec, ButtonState, Cache, Claim, CustomButton, EditorEnv, Reads, RepoAt,
    RepoRead, Scope, custom_button_for, snapshot,
};
pub use top_run::{ButtonRun, Detached, Starter, run_button};

/// A word after `top` (`refresh`, `sweep`) is another command's; `run` leaves it to that command.
pub const ROUTES: &[&[&str]] = &[&["top", "run"], &["top", "menu"]];
