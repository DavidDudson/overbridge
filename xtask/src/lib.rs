//! Rules are in `.agents/rules/rust-build.md`.

pub mod config;
pub mod error;
pub mod rules;
pub mod source;
pub mod violation;
pub mod workspace;

pub use error::Failure;
pub use violation::Violation;
pub use workspace::{report, run_arch};
