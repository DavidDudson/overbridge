//! Read-only folds over the history files `overbridge` keeps in `<meta>/history` and `<meta>/hook-timing`.
//!
//! The goldens in `tests/golden` pin the output over a fixed fixture set. A `--by` view this crate does not fold is reported as unknown.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod asked;
mod asks;
mod attempts;
mod blocked;
pub mod buckets;
mod cache;
mod call_text;
mod call_views;
pub mod calls;
pub mod capacity;
pub mod ci_cost;
pub mod ci_prices;
mod context_view;
pub mod cost_total;
pub mod deps;
mod error;
mod legacy_words;
pub use error::{HistoryError, PlanError};
pub mod export;
mod faults;
pub mod filter;
mod flaky;
pub mod hooks;
mod human;
mod jobs;
mod lean;
mod loops;
pub mod lsp;
pub mod num;
pub mod ordered;
mod parts;
pub mod perf;
pub mod perf_cmd;
mod pr_view;
mod pressure;
pub mod prices;
mod prs;
mod queue;
mod reach;
mod reclaims;
pub mod recommended;
pub mod record;
mod report;
mod repos;
mod review_report;
mod reviews;
pub mod runout;
pub mod series;
mod spend;
mod stages;
pub mod store;
mod summary;
pub mod time;
mod totals;
pub use totals::{Totals, totals};
mod trends;
mod usage_view;
pub mod views;
pub mod work_type;
