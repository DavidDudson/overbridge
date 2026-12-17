//! Read-only folds over the history files `overbridge` keeps in `<meta>/history` and `<meta>/hook-timing`.
//!
//! Output is byte-identical to the TypeScript `overbridge history`: the goldens in `tests/golden` are its
//! output over a fixed fixture set. A `--by` view this crate does not fold yet is reported as unported so the
//! caller falls back to the TypeScript command.

pub mod blocked;
pub mod cache;
mod call_git;
mod call_views;
pub mod calls;
pub mod context_view;
pub mod deps;
pub mod export;
pub mod faults;
pub mod filter;
pub mod hooks;
pub mod human;
pub mod jobs;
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
