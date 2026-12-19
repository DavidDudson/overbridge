//! The architecture checker behind `cargo xtask arch` and `cargo test -p xtask`.
//!
//! Each rule is a pure function from parsed input to `Vec<Violation>`; `run_arch` is the thin shell that
//! reads the workspace and feeds them. Rules are in `.agents/rules/rust-build.md`.

pub mod config;
pub mod error;
pub mod rules;
pub mod source;
pub mod violation;
pub mod workspace;

pub use error::Failure;
pub use violation::Violation;
pub use workspace::{report, run_arch};
