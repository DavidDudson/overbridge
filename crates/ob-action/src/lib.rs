//! The action API: one `POST /v1/action` for every mutation, shared by obd and its clients.
//!
//! A request names an action, its arguments, an idempotency key and the client. The daemon refuses what it cannot
//! vouch for ([`refuse`]), maps the rest to one command line ([`argv`]) and runs it once per key ([`Ledger`]).

mod ledger;
mod request;

pub use ledger::{Begin, Entry, Ledger, Outcome, Snapshot};
pub use ob_proto::gui::{
    DiffView, EditedFile, Edits, FileIndex, FindingSeverity, HeldMark, HunkIndex, RepoDiff, Scope,
    Span, TurnSpan,
};
pub use request::{
    Action, CARRIED_ENV, Refusal, Request, Response, Status, argv, check_words, from_words,
    is_pane_id, refuse,
};

/// A request of another version is refused.
pub const SCHEMA_VERSION: u32 = 1;

pub const ROUTE: &str = "/v1/action";

pub const BODY_MAX: usize = 1 << 16;

/// In the daemon's folder (0600): a person's frontends read it, an agent never does.
pub const HUMAN_TOKEN_FILE: &str = "action-human-token";

/// What a person's approval sends.
pub const SHIP_PROMPT: &str = "/ship-pr";

/// In the meta folder (0600).
pub const LEDGER_FILE: &str = "action-ledger.json";

/// Marks a process the daemon started to run an action: it runs locally and never forwards again.
pub const LOCAL_VAR: &str = "OVERBRIDGE_ACTION_LOCAL";
