//! The log of the actions overbridge takes on its own, one for all workspaces, under `<meta>/automation/`.
//!
//! `events.<seq>.jsonl` holds what was done, failed or skipped. No-op scans collapse into runs (`idle-open.json`) and
//! close into `idle.<seq>.jsonl`. Each stream has its own size bound, so scans never push out merges and wakes.

mod config;
mod entry;
mod note;
mod read;
mod store;

pub use config::AutomationSection;
pub use entry::{Entry, Outcome, Record};
pub use note::Note;
pub use read::{Cursor, CursorError, Page, Query};
pub use store::Log;

#[cfg(test)]
mod tests;
