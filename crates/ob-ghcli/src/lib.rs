//! The plain `gh` process runner and the rate-limit gate, with no HTTP client.
//!
//! [`GhProcess`] and [`gh_run`] are the only spawns of `gh`: each is time-limited and metered. [`RateGate`] pauses
//! callers after a rate-limit reply.

mod ci;
mod cli;
mod rate;

pub use ci::{GhOut, gh_run, gh_run_within};
pub use cli::{CliError, GhBytes, GhCall, GhExit, GhOutput, GhProcess, GhRunner};
pub use ob_meter::gh::is_rate_limited;
pub use rate::{Clock, Hold, Observed, RateBudget, RateGate, RateStats, system_clock};
