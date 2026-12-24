//! The architecture checker behind `cargo xtask arch` and `cargo test -p xtask`. Rules are in
//! `.agents/rules/rust-build.md`.
//!
//! Each rule is a pure function from parsed input to `Vec<Violation>`; `run_arch` is the thin shell.

pub mod config;
pub mod error;
pub mod rules;
pub mod source;
pub mod violation;
pub mod workspace;

pub use error::Failure;
pub use violation::Violation;
pub use workspace::{report, run_arch};
