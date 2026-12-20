//! Sandbox policy in observe mode. Nothing here blocks a call: a tool call's accesses (network, localhost, filesystem, external
//! programs, tools) are judged against the root `sandbox:` rules and each one that would prompt or block is kept as an event.

mod access;
pub mod config;
mod event;
mod judge;
pub mod report;

pub use access::Ctx;
pub use config::SandboxSection;
pub use event::{Call, events};
