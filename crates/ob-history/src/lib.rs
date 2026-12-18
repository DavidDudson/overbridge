//! Read-only folds over the history files `overbridge` keeps in `<meta>/history` and `<meta>/hook-timing`.
//!
//! Output is byte-identical to the TypeScript `overbridge history`: the goldens in `tests/golden` are its
//! output over a fixed fixture set. A `--by` view this crate does not fold yet is reported as unported so the
//! caller falls back to the TypeScript command.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

pub mod blocked;
pub mod cache;
mod call_text;
mod call_views;
pub mod calls;
pub mod context_view;
pub mod deps;
mod error;
pub use error::{HistoryError, PlanError};
pub mod export;
pub mod faults;
pub mod filter;
pub mod hooks;
pub mod human;
pub mod jobs;
pub mod lsp;
pub mod num;
pub mod ordered;
pub mod perf;
pub mod perf_cmd;
pub mod pr_view;
pub mod pressure;
pub mod prices;
pub mod prs;
pub mod queue;
pub mod reclaims;
pub mod record;
mod report;
pub mod repos;
pub mod review_report;
pub mod reviews;
pub mod series;
pub mod stages;
pub mod store;
pub mod summary;
pub mod time;
mod usage_view;
pub mod views;
