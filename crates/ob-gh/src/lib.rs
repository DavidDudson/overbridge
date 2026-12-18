//! In-process GitHub access for the overbridge server.
//!
//! [`RateGate`] is the port of `src/rate-limit.ts`: a rate-limit reply pauses every call until GitHub's reset, and a low
//! points reading holds back everything but cache misses. [`GhClient`] sends GraphQL and REST over one pooled connection
//! and feeds every reply to the gate. Nothing here spawns `gh` for a read; the token is read once, when the client is built.
//! [`GhBulk`] is the item store behind `overbridge gh` (`src/gh-bulk.ts`), with its request/reply API and command.

mod api;
mod bulk;
mod checks;
mod ci_logs;
mod client;
mod cmd;
mod context;
mod context_files;
mod context_reads;
mod context_store;
mod files;
mod gates;
mod item;
mod mention;
mod notif;
mod pr_batch;
mod pr_green;
mod prlist;
mod prlist_read;
mod probe;
mod query;
mod rate;
mod review_rows;
mod reviewers;
mod rows;
mod status;
mod time;

#[cfg(test)]
mod testkit;

pub use api::{
    GhReply, GhRequest, Invalidation, MAX_LIST, MAX_NUMBERS, handle_invalidate,
    handle_invalidate_with, handle_read, parse_invalidation, parse_reply, parse_request,
    read_locally, request_problem, run_gh_request,
};
pub use bulk::{
    BulkReply, GhBulk, GhBulkPolicy, GhBulkStats, GraphQl, Held, ItemRead, ListRead, ListValue,
    Need, ReadOptions, Source, ttl_of,
};
pub use checks::{
    CheckBucket, CheckRow, Context, FailClass, RERUN_BUDGET, RunIds, bucket_of, classify,
    looks_infra, newest_per_name, row_of, run_ids,
};
pub use ci_logs::{
    Fetched, GhOut, Hint, LogError, LogStore, Section, fetch_detail, fetch_gated, fetch_logs,
    gh_run, render_hinted, render_sections,
};
pub use client::{ClientConfig, ClientStats, GhClient, GhError, RestReply, Token};
pub use cmd::{ClaimedPr, GH_USAGE, GhDeps, gh_command, group_refs, parse_ref, render_items};
pub use context::{
    CONTEXT_VERSION, ConflictFacts, ContextCheck, ContextComment, ContextProbe, ContextReview,
    ContextReviewer, ContextThread, FailingCheck, Git, GitResult, LogTarget, MAX_COMMENTS,
    MAX_THREADS, PrContext, RawContext, UNPROBED_TTL_MS, conflict_of, context_key_of,
    context_query, failing_rows, is_fresh, log_target_of, parse_context, rollup_of,
};
pub use context_files::{
    bundle_file, context_dir, list_stored, probe_of, read_stored, write_stored,
};
pub use context_reads::{BareGit, BareOf, ContextReads};
pub use context_store::{
    ContextDeps, ContextFailed, ContextOk, ContextReply, ContextStats, LOG_LINES, MAX_LOGS,
    PrContextStore,
};
pub use gates::{
    MAX_FAILING, carry_seen_at, ci_from_rollup, failing_checks, gate_row, gate_rows, pending_checks,
};
pub use item::{
    COMMENTS_KEPT, ClosedBy, DEFAULT_FIELDS, GhItem, ITEM_FIELDS, ItemComment, ItemKind,
    PR_ONLY_FIELDS, STATE_FIELDS, age_text, item_line, linked_lines, pick,
};
pub use mention::{
    URLS_PER_QUERY, is_github_item, mention_query, mention_variables, mentions_user,
    parse_mention_reply, scan_mentions,
};
pub use notif::{
    DEFAULT_POLL_SECONDS, MAX_POLL_SECONDS, NOTIFS_PER_PAGE, NotifAnswer, NotifSource, NotifState,
    NotifVerdict, is_quiet, judge_notifs, notif_request, notif_state_path, probe_notifs,
    read_notif_state, watched_keys, write_notif_state,
};
pub use pr_batch::{
    BatchPr, BatchReply, BatchView, PR_SETTLED_TTL_MS, PR_TTL_MS, PRS_PER_QUERY, batch_query,
    parse_batch, settled, ttl_for, view_json,
};
pub use pr_green::{GREEN_FILE, green_at, read_greens, record_greens};
pub use prlist::{
    FULL_MAX_AGE_MS, FullRead, NOTIF_RETRY_MS, PRLIST_TTL_MS, PrListCache, PrListDeps, PrListKind,
    PrListService, Served, handle_refresh_prlist, keep_rows, prlist_path, read_prlist,
    refresh_prlist, write_prlist,
};
pub use prlist_read::{
    MERGED_PAGE_SIZE, MERGED_WINDOW_MS, PARALLEL_CALLS, PR_FRAGMENT, PRS_PER_CALL, Search,
    detail_graphql, merged_query, read_full_rows, read_my_prs, rows_from_details,
    search_from_reply, search_graphql,
};
pub use probe::{
    MAX_PAGE_SIZE, PAGE_HEADROOM, PROBE_QUERY, Probe, REVIEW_PAGE_SIZE, combined_signature,
    page_size_for, parse_probe, read_probe, review_search_string, search_query,
};
pub use query::{
    ITEMS_PER_QUERY, Parsed, SearchResult, build_heads_query, build_items_query,
    build_search_query, is_safe_branch, map_item, parse_heads, parse_items, parse_search,
    search_text,
};
pub use rate::{
    Clock, DEFAULT_PAUSE_MS, Hold, MAX_PAUSE_MS, MIN_PAUSE_MS, Observed, RateBudget, RateGate,
    RateStats, is_rate_limited, system_clock,
};
pub use review_rows::{
    filter_orgs, merge_rows, read_reviews, review_query, row_from_node, rows_from_reviews,
};
pub use reviewers::{
    Author, Check, Comment, RabbitClock, Request, Review, ReviewerView, Thread, Unresolved,
    count_bot_unresolved, count_human_unresolved, count_unresolved, rabbit_state,
    reviewer_statuses, reviewer_statuses_at, short_duration,
};
pub use rows::{
    PrView, activity_of, checks_cut, map_pr, merged_row_of, open_row_of, strip_control,
};
pub use status::{
    NextAction, PrStatus, STATUS_TAIL_LINES, StatusBase, StatusChecks, StatusFacts, StatusFailed,
    StatusGate, StatusNext, StatusReview, StatusReviews, StatusThread, StatusThreads, WatchState,
    next_of, shell_word, status_of,
};
pub use time::{iso_text, parse_utc};
