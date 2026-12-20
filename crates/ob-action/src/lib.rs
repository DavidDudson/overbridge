//! The action API: one `POST /v1/action` for every mutation, shared by obd and its clients.
//!
//! A request names an action, its arguments, an idempotency key and the client. The daemon refuses what it cannot
//! vouch for ([`refuse`]), maps the rest to one command line ([`argv`]) and runs it once per key ([`Ledger`]).

mod ledger;
mod request;

pub use ledger::{Begin, Ledger, Outcome};
pub use request::{Action, Refusal, Request, Response, Status, argv, from_words, refuse};

/// The schema version of the action API; a request of another version is refused.
pub const SCHEMA_VERSION: u32 = 1;

/// The path of the route.
pub const ROUTE: &str = "/v1/action";

/// The largest request body.
pub const BODY_MAX: usize = 1 << 16;

/// The environment variable that marks a process the daemon started to run an action: it runs locally and never forwards again.
pub const LOCAL_VAR: &str = "OVERBRIDGE_ACTION_LOCAL";
