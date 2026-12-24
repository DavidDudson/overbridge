//! Sandbox policy in observe mode: nothing blocks a call. Accesses (network, localhost, filesystem, external programs,
//! tools) are judged against the root `sandbox:` rules; ones that would prompt or block are kept as events.

mod access;
pub mod config;
mod event;
mod judge;
pub mod report;

pub use access::Ctx;
pub use config::SandboxSection;
pub use event::{Call, events};
