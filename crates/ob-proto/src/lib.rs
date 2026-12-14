//! Wire types for the hook protocol, shared by the TypeScript and Rust implementations.
//!
//! Pure data: serde types and their JSON Schemas. No I/O, no clock, no environment.

pub mod hook;
pub mod schema;
pub mod tools;

pub use hook::{HookDecision, HookEvent, HookInput, HookOutput, HookSpecificOutput, Permission};
