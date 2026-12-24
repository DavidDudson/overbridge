//! GUI view-model builders. Each is a pure function from the data the server already holds (the shapes the TypeScript
//! `readState`, `readTopCache` and `readWorklist` return) to a model of `ob_proto::gui`, the twin of `src/gui-model.ts`.
//! No file, clock or socket is touched here: a caller reads, parses into the input types and calls a builder.
//!
//! Object key order in the inputs is the order the TypeScript side lists in (`Object.entries`), so a map that the
//! output keeps in order is read as [`Ordered`], never as a sorted map.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

pub mod apps;
mod caches;
mod facts;
pub mod held;
mod ordered;
mod progress;
pub mod proposals;
pub mod prs;
pub mod read;
pub mod requests;
pub mod review;
pub mod sidebar;
mod silence;
mod state;
pub mod tasks;
pub mod top;
pub mod turns;
pub mod worklist;

pub use ordered::Ordered;
pub use silence::Silence;
