//! What git says of a stopped workspace. The pane and obd share it, so both call a workspace stalled alike.

mod base;
mod facts;

pub use base::{base_branch, claims_of, default_base, registered_branch};
pub use facts::{Claim, GitFacts, Probe};
