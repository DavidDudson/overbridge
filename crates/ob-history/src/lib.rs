//! Read-only folds over the history files `overbridge` keeps in `<meta>/history` and `<meta>/hook-timing`.
//!
//! Output is byte-identical to the TypeScript `overbridge history`: the goldens in `tests/golden` are its
//! output over a fixed fixture set. A `--by` view this crate does not fold yet is reported as unported so the
//! caller falls back to the TypeScript command.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod blocked;
mod cache;
mod call_text;
mod call_views;
mod calls;
mod context_view;
pub mod deps;
mod error;
pub use error::{HistoryError, PlanError};
pub mod export;
mod faults;
mod filter;
pub mod hooks;
mod human;
mod jobs;
pub mod lsp;
pub mod num;
pub mod ordered;
pub mod perf;
pub mod perf_cmd;
mod pr_view;
mod pressure;
pub mod prices;
mod prs;
mod queue;
mod reclaims;
pub mod record;
mod report;
mod repos;
mod review_report;
mod reviews;
pub mod series;
mod stages;
pub mod store;
mod summary;
pub mod time;
mod usage_view;
pub mod views;
