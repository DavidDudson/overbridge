//! The watch: what brings a finished workspace back, what a nudge says, and when a blocked workspace thaws.
//!
//! Every function is pure: the clock, GitHub and the multiplexer stay with the caller.

#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod blocker;
mod cause;
mod ci;
mod cleanup_mark;
mod comments;
mod config;
mod digest;
mod entries;
mod facts;
mod hold;
mod mainred;
mod need;
mod nudge;
#[cfg(test)]
mod testkit_bots;
mod tick;
mod trigger;
mod unreadable;
mod waits;
mod wake;

pub use blocker::{
    BlockAction, BlockEffect, BlockRead, BlockReads, BlockVerdict, GoneBlock, PrBlockDecision,
    block_actions, describe_blocker, gone_blocks, parse_pr_blocker, pr_block_refusal,
    pr_block_verdict, pr_blocked, pr_blocked_next, pr_changed_prompt, pr_merged_prompt, seen_of,
};
pub use cause::{
    Cause, CauseKind, causes_closed, causes_gone, causes_of_layers, causes_of_triggers,
};
pub use ci::{CiProvider, MainStatuses};
pub use cleanup_mark::{MarkWait, mark_waits, marks_waiting, stale_marks};
pub use comments::{
    CommentLedger, CommentTarget, Older, PostedComment, PrLedger, PrPage, Source, comment_body,
    comment_summary, comment_targets, comments_query, fresh_comments, parse_comments, task_comment,
};
pub use config::{LastSession, NudgeConfig, Session, Sessions, WatchConfig};
pub use digest::{DigestSource, age_text, digest_of};
pub use entries::{
    EnrollFacts, Fresh, LayersOf, WATCH_RETRY_MS, WatchMark, WatchedClaim, enroll_entry,
    find_watch_key, holds_watched_branch, idle_expired, is_paused, is_resting, mark_failed,
    match_watch_key, retry_held, should_watch, stopped_since_watch, toggle_watch, unwatch,
    watch_key, watch_marks, watched_claims, watched_workspaces,
};
pub use facts::{Activity, CheckContext, MAX_FAILING, MainBreak, PrFacts, failing_checks};
pub use hold::{DraftHold, draft_hold_of, fails_only_with_main, main_break_of};
pub use mainred::{
    BreakingMerge, CheckResult, MainCheck, MainRead, MainRedError, MainStatus, main_red_query,
    parse_main_red, read_main_red, read_main_status, renamed, without_checks,
};
pub use need::{Need, NeedKind, need_hash, needs_of, without_main_only};
pub use nudge::{
    Holder, MainCandidate, MainRole, NudgeDecision, NudgeLabel, NudgeLayer, NudgeSettings,
    decide_nudge, duplicates_of, holder_order, nudge_about, nudge_label, nudge_message,
    record_sent, route_main_fix,
};
pub use tick::{
    WATCH_STARTUP_MS, WATCH_TICK_MS, claim_watch, is_due, release_watch, take_single_flight,
};
pub use trigger::{
    OPEN_GATE, PUSH_AND_STOP, TaskLayer, Trigger, TriggerGate, TriggerKind, WATCH_MARKER, Wants,
    manual_triggers, mark_fired, mark_sent, new_bot_activity, prompt_for, rearm_fired,
    triggers_for, wants_of,
};
pub use unreadable::{
    RepoReaders, RepoReads, UNREADABLE_AFTER_MS, Unreadable, UnreadableNotice, UnreadableRepos,
    repo_readers, unreadable_step,
};
pub use waits::{
    FinishedRun, MainBranch, RunKey, Runs, WAIT_FORMS, WaitEnd, WaitReads, WaitVerdict,
    describe_wait, parse_runs, parse_wait, run_key, stranding, wait_ends, wait_verdict, waiting,
};
pub use wake::{calls_for_wake, thaws, thaws_any};
