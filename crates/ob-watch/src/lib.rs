//! The watch: what brings a finished workspace back, what a nudge says, and when a blocked workspace thaws.
//!
//! Every function is a pure function of its arguments: the clock, GitHub and the multiplexer
//! stay with the caller, so the rules are tested over literals and agree with the TypeScript ones on recorded fixtures.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod blocker;
mod cause;
mod cleanup_mark;
mod config;
mod digest;
mod entries;
mod facts;
mod hold;
mod mainred;
mod need;
mod nudge;
mod tick;
mod trigger;
mod wake;

pub use blocker::{
    BlockAction, BlockEffect, BlockRead, BlockReads, BlockVerdict, PrBlockDecision, block_actions,
    describe_blocker, parse_pr_blocker, pr_block_refusal, pr_block_verdict, pr_blocked,
    pr_blocked_next, pr_changed_prompt, pr_merged_prompt, seen_of,
};
pub use cause::{Cause, CauseKind, causes_of_layers, causes_of_triggers};
pub use cleanup_mark::{MarkWait, mark_waits, marks_waiting, stale_marks};
pub use config::{NudgeConfig, WatchConfig};
pub use digest::{DigestSource, age_text, digest_of};
pub use entries::{
    EnrollFacts, Fresh, LayersOf, WATCH_RETRY_MS, WatchMark, WatchedClaim, enroll_entry,
    find_watch_key, holds_watched_branch, idle_expired, is_paused, is_resting, mark_failed,
    match_watch_key, retry_held, should_watch, stopped_since_watch, toggle_watch, unwatch,
    watch_key, watch_marks, watched_claims, watched_workspaces,
};
pub use facts::{Activity, CheckContext, MAX_FAILING, MainBreak, PrFacts, failing_checks};
pub use hold::{DraftHold, draft_hold_of, fails_only_with_main, main_break_of};
pub use mainred::{MainRedError, main_red_query, parse_main_red, read_main_red};
pub use need::{Need, NeedKind, need_hash, needs_of, without_main_only};
pub use nudge::{
    Holder, MainCandidate, MainRole, NudgeDecision, NudgeLayer, NudgeSettings, decide_nudge,
    duplicates_of, holder_order, nudge_message, record_sent, route_main_fix,
};
pub use tick::{
    WATCH_STARTUP_MS, WATCH_TICK_MS, claim_watch, is_due, release_watch, take_single_flight,
};
pub use trigger::{
    OPEN_GATE, PUSH_AND_STOP, TaskLayer, Trigger, TriggerGate, TriggerKind, WATCH_MARKER, Wants,
    manual_triggers, mark_fired, new_bot_activity, prompt_for, rearm_fired, triggers_for, wants_of,
};
pub use wake::{calls_for_wake, thaws, thaws_any};
