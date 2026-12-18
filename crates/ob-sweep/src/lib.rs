//! The removal paths: which merged workspaces the sweep removes, which ended ones the reaper removes, and which review
//! environments open, refresh and finish.
//!
//! Ports of `src/merge-sweep.ts`, `src/auto-remove.ts` and `src/review-env.ts`. Every function is a pure function of its
//! arguments: git, GitHub, the multiplexer, the clock and the state file stay with the caller, which reads the facts a rule
//! asks a port for and runs the removals and state edits this crate returns as data. Every path skips an orchestration tab
//! and an admin, iceboxed or review workspace. `reads` is the one module that touches files: the per-workspace reads the
//! sweep and the watch share.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod common;
pub mod reads;
mod reaper;
mod review;
mod sweep;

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
    every_claim_has_pr, marked_candidates, record_blocks, single_claim, stale_candidates,
    sweep_candidates, sweep_merged, verdict_for,
};
