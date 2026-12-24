//! The removal paths as pure rules.
//!
//! which merged workspaces the sweep removes, which ended ones the reaper removes, and which review environments open, refresh
//! and finish. Git, GitHub, the multiplexer, the clock and the state file stay with the caller, which answers the ports and runs
//! the returned removals and state edits. Every path skips an orchestration tab and an admin, iceboxed or review workspace.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod block;
mod common;
mod reaper;
mod review;
mod sweep;

pub use block::{BlockerDecision, BlockerFacts, BlockerVerdict, blocker_verdict, merged_prompt};
pub use common::{PortError, REMOVING_GRACE_MS, is_older, is_orchestration_tab, is_removing};
pub use reaper::{GIT_RECHECK_MS, ReapCandidate, ReapPort, ReapResult, Reaper};
pub use review::{
    REVIEW_ROWS_MAX_AGE_MS, ReviewEnvConfig, ReviewFailure, ReviewOpen, ReviewPlan, ReviewPort,
    ReviewRefresh, ReviewReport, ReviewRow, ReviewRows, ReviewTick, fresh_review_rows,
    refresh_prompt, review_key, review_plan, review_prompt, review_tick, review_ws_name,
};
pub use sweep::{
    AgentFacts, AgentSource, MERGE_SWEEP_MS, REMOVE_RETRY_MAX_MS, REMOVE_RETRY_MS, Refresh,
    Removal, SweepFacts, SweepOutcome, Verdict, VerdictInput, claim_sweep, error_holds,
    every_claim_has_pr, marked_candidates, record_blocks, record_marks, single_claim,
    stale_candidates, sweep_candidates, sweep_merged, verdict_for,
};
