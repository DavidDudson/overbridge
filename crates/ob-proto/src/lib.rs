//! Wire types for the hook protocol and the files overbridge keeps, shared by the TypeScript and Rust
//! implementations.
//!
//! Pure data: serde types and their JSON Schemas. No I/O, no clock, no environment.

#![deny(clippy::arithmetic_side_effects)]

#[macro_use]
mod macros;

pub mod agent;
pub mod doc;
pub mod extra;
pub mod gui;
pub mod history;
pub mod hook;
pub mod schema;
pub mod state;
pub mod tools;

pub use doc::Doc;
pub use extra::Extra;
pub use hook::{HookDecision, HookEvent, HookInput, HookOutput, HookSpecificOutput, Permission};
