//! Read-only folds over the history files `overbridge` keeps in `<meta>/history` and `<meta>/hook-timing`.
//!
//! Output is byte-identical to the TypeScript `overbridge history`: the goldens in `tests/golden` are its
//! output over a fixed fixture set. A `--by` view this crate does not fold yet is reported as unported so the
//! caller falls back to the TypeScript command.

pub mod hooks;
pub mod num;
pub mod store;
