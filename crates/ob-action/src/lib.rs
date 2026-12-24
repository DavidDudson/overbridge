//! The action API: one `POST /v1/action` for every mutation, shared by obd and its clients.
//!
//! A request names an action, its arguments, an idempotency key and the client. The daemon refuses what it cannot
//! vouch for ([`refuse`]), maps the rest to one command line ([`argv`]) and runs it once per key ([`Ledger`]).

mod error;
mod ledger;
mod request;
mod runner;
mod worktree;

pub use error::Failure;
pub use ledger::{Begin, Entry, Ledger, Outcome, Snapshot};
pub use request::{
    Action, CARRIED_ENV, Refusal, Request, Response, Status, argv, from_words, is_pane_id, refuse,
};
pub use runner::{Git, SystemGit};
pub use worktree::{
    DiffHost, DiffView, HeldMark, PatchArgs, PatchKind, RepoDiff, RepoTrees, Scope, Tier, TurnSpan,
};

/// The schema version of the action API; a request of another version is refused.
pub const SCHEMA_VERSION: u32 = 1;

/// The path of the route.
pub const ROUTE: &str = "/v1/action";

/// The largest request body.
pub const BODY_MAX: usize = 1 << 16;

/// The file in the daemon's folder that holds the human token (0600): a person's frontends read it, an agent never does.
pub const HUMAN_TOKEN_FILE: &str = "action-human-token";

/// The file in the meta folder (0600) where the daemon keeps the idempotency ledger between runs.
pub const LEDGER_FILE: &str = "action-ledger.json";

/// The environment variable that marks a process the daemon started to run an action: it runs locally and never forwards again.
pub const LOCAL_VAR: &str = "OVERBRIDGE_ACTION_LOCAL";
