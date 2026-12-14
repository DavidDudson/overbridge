//! In-process GitHub access for the overbridge server.
//!
//! [`RateGate`] is the port of `src/rate-limit.ts`: a rate-limit reply pauses every call until GitHub's reset, and a low
//! points reading holds back everything but cache misses. [`GhClient`] sends GraphQL and REST over one pooled connection
//! and feeds every reply to the gate. Nothing here spawns `gh` for a read; the token is read once, when the client is built.
//! [`GhBulk`] is the item store behind `overbridge gh` (`src/gh-bulk.ts`), with its request/reply API and command.

mod api;
mod bulk;
mod client;
mod cmd;
mod item;
mod query;
mod rate;
mod time;

#[cfg(test)]
mod testkit;

pub use api::{
    GhReply, GhRequest, Invalidation, MAX_LIST, MAX_NUMBERS, handle_invalidate, handle_read,
    parse_invalidation, parse_request, request_problem, run_gh_request,
};
pub use bulk::{
    BulkReply, GhBulk, GhBulkPolicy, GhBulkStats, GraphQl, Held, ItemRead, ListRead, ListValue,
    Need, ReadOptions, Source, ttl_of,
};
pub use client::{ClientConfig, ClientStats, GhClient, GhError, RestReply, Token};
pub use cmd::{ClaimedPr, GH_USAGE, GhDeps, gh_command, group_refs, parse_ref, render_items};
pub use item::{
    COMMENTS_KEPT, ClosedBy, DEFAULT_FIELDS, GhItem, ITEM_FIELDS, ItemComment, ItemKind,
    PR_ONLY_FIELDS, STATE_FIELDS, age_text, item_line, linked_lines, pick,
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
