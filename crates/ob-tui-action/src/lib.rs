//! The daemon action API: every mutation a frontend asks of obd travels as one [`Request`] and comes back as one [`Reply`].
//!
//! The envelope is `{schema, action, args, idempotencyKey, clientId}` posted to [`ROUTE`]. A verb in [`VERBS`] says which `ob` command the
//! daemon runs for an action and which arguments it takes, so the frontends only name an action and the daemon owns what it does. The
//! server side lives in `obd`; this crate has no I/O.
//!
//! This is the minimal interface the stateless-frontends epic needs until the daemon's own action API (#1505) lands; the wire shape follows
//! that issue, so the verbs here move over unchanged.

mod agent;
mod config;
mod propose;
mod request;
mod top;
mod verb;
mod wire;
mod workspace;

pub use config::ActionSection;
pub use verb::{ArgError, Args, Plan, Verb, find};
pub use wire::{Reply, Request, Status};

/// The version of the envelope. A request of another version is refused with a message naming both.
pub const SCHEMA_VERSION: u32 = 1;

/// Where the daemon takes an action.
pub const ROUTE: &str = "/v1/action";

/// Every action the daemon runs, by name. Each frontend feature adds its verbs here.
pub const VERBS: &[Verb] = &[
    propose::DECIDE,
    request::APPROVE,
    request::DENY,
    workspace::RM,
    agent::SEND,
    agent::ICEBOX,
    agent::THAW,
    top::APP_START,
    top::APP_STOP,
    top::BUTTON_PRESS,
    top::WATCH_TOGGLE,
    top::PR_READY,
    top::PR_MERGE,
];
