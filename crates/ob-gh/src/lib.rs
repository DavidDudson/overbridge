//! In-process GitHub access for the overbridge server.
//!
//! On a rate-limit reply [`RateGate`] pauses every call until GitHub's reset; a low points reading holds back
//! all but cache misses. [`GhClient`] sends GraphQL and REST over one pooled connection and feeds every reply
//! to the gate. No read through [`GhClient`] spawns `gh`; the token is read once, when the client is built. [`GhBulk`] is the item
//! store behind `overbridge gh`, with its request/reply API and command.

mod api;
mod bulk;
mod checks;
mod ci;
mod cli;
mod client;
mod cmd;
mod context;
mod context_files;
mod context_reads;
mod context_store;
mod failed_log;
mod failure;
mod files;
mod gates;
mod interdiff;
mod item;
mod light;
mod listen_hint;
mod mention;
mod notif;
mod passthrough;
mod pending;
mod pr_batch;
mod pr_diff;
mod pr_green;
mod pr_times;
mod prlist;
mod prlist_read;
mod probe;
mod query;
mod rate;
mod read_error;
mod reply_error;
mod review_rows;
mod reviewers;
mod rows;
mod status;
#[cfg(test)]
mod testkit_bots;

#[cfg(test)]
mod testkit;

pub use api::{
    GhReply, GhRequest, Invalidation, handle_invalidate, handle_invalidate_with, handle_read,
    parse_invalidation, parse_reply, parse_request, read_locally, request_problem, run_gh_request,
};
pub use bulk::{
    BulkReply, GhBulk, GhBulkPolicy, GhBulkStats, GraphQl, Held, ItemRead, ListRead, ListValue,
    Need, ReadOptions, Source, ttl_of,
};
pub use checks::{
    CheckBucket, CheckRow, Context, FailClass, RERUN_BUDGET, RunIds, bucket_of, newest_per_name,
    row_of,
};
pub use ci::{
    CiRuns, Fetched, GhOut, Hint, LogError, ReadLog, Section, gh_run, gh_run_within, render_hinted,
    render_sections,
};
pub use cli::{CliError, GhBytes, GhCall, GhExit, GhOutput, GhProcess, GhRunner};
pub use client::{ClientConfig, ClientStats, GhClient, GhError, RestReply, Token};
pub use cmd::{ClaimedPr, GhDeps, gh_command};
pub use context::{
    CONTEXT_VERSION, ConflictFacts, ContextCheck, ContextComment, ContextProbe, ContextReview,
    ContextReviewer, ContextThread, FailingCheck, Git, GitResult, LogTarget, MAX_THREADS,
    PrContext, RawContext, conflict_of, is_fresh, parse_context,
};
pub use context_files::{bundle_file, context_dir, list_stored, read_stored, write_stored};
pub use context_reads::{BareGit, BareOf, ContextReads};
pub use context_store::{
    ContextDeps, ContextFailed, ContextOk, ContextReply, ContextStats, PrContextStore,
};
pub use failed_log::{
    DEFAULT_TAIL, LogReply, MAX_JOBS, Shown, check_report, failed_log, render_failed, show_log,
};
pub use failure::GhFailure;
pub use gates::{MAX_FAILING, carry_seen_at, failing_checks, gate_rows};
pub use item::{ClosedBy, GhItem, ItemComment, ItemKind, ItemRef, age_text};
pub use light::{LightError, build_light_queries, light_items, light_repository};
pub use listen_hint::strip_listen_hint;
pub use mention::{
    is_github_item, mention_query, mentions_user, parse_mention_reply, scan_mentions,
};
pub use notif::{
    NotifAnswer, NotifSource, NotifState, NotifVerdict, WatchKeys, judge_notifs, probe_notifs,
    read_notif_state, write_notif_state,
};
pub use ob_meter::gh::is_rate_limited;
pub use ob_prlist::{Author, Check, Comment, Request, Review, ReviewerView, Thread, Unresolved};
pub use passthrough::{ApiOut, ApiRead, api_endpoint, api_read};
pub use pending::{
    Found, Graphql, LineComment, PendingNote, PendingReview, add as add_pending,
    add_to as add_to_pending, discard as discard_pending, edit as edit_pending,
    find as find_pending, submit as submit_pending, unplaceable, withdraw as withdraw_pending,
};
pub use pr_batch::{
    BatchPr, BatchReply, BatchView, PR_SETTLED_TTL_MS, PR_TTL_MS, PRS_PER_QUERY, batch_query,
    parse_batch, settled, ttl_for,
};
pub use pr_diff::{DiffCache, open_pr_diff, pr_diff, pr_diff_locally};
pub use pr_green::{GREEN_FILE, record_greens};
pub use pr_times::{TIMES_FILE, record_times};
pub use prlist::{
    FullRead, PrListCache, PrListDeps, PrListKind, PrListService, Served, handle_refresh_prlist,
    keep_rows, refresh_prlist,
};
pub use prlist_read::{
    MERGED_WINDOW_MS, PR_FRAGMENT, Search, detail_graphql, merged_query, read_full_rows,
    read_my_prs, search_graphql,
};
pub use probe::{
    MAX_PAGE_SIZE, PROBE_QUERY, Probe, REVIEW_PAGE_SIZE, combined_signature, page_size_for,
    parse_probe, read_probe, review_search_string, search_query,
};
pub use query::{
    Parsed, SearchResult, build_items_query, map_item, parse_heads, parse_items, parse_search,
    search_text,
};
pub use rate::{Clock, Hold, Observed, RateBudget, RateGate, RateStats, system_clock};
pub use read_error::ReadError;
pub use reply_error::ReplyError;
pub use review_rows::{ReviewRead, read_reviews, review_detail_query};
pub use rows::{PrView, checks_cut};
pub use status::{
    NextAction, PrStatus, StatusBase, StatusChecks, StatusFacts, StatusFailed, StatusGate,
    StatusNext, StatusReview, StatusReviews, StatusThread, StatusThreads, WatchState, next_of,
    status_of,
};
