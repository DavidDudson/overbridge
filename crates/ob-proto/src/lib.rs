//! Wire types for the hook protocol and the files overbridge keeps.
//!
//! Pure data: serde types and their JSON Schemas. No I/O, no clock, no environment.

#[macro_use]
mod macros;

pub mod agent;
pub mod check_output;
pub mod clicks;
pub mod doc;
pub mod extra;
pub mod gui;
pub mod history;
pub mod hook;
pub mod identity;
#[cfg(feature = "schema")]
pub mod schema;
pub mod state;
pub mod state_view;
pub mod tools;
pub mod wire;

pub use doc::Doc;
pub use extra::Extra;
pub use hook::Permission;
