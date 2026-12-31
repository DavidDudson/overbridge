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

use std::path::Path;

use serde_json::Value;

/// The log in `meta`, held to the limits of the root config: `config` is its text, parsed with `parse`.
#[must_use]
pub fn automation_log(
    meta: &Path,
    config: std::io::Result<String>,
    parse: impl FnOnce(&str) -> Option<Value>,
) -> Log {
    Log::new(meta, AutomationSection::of_root(config, parse))
}

/// The log in `meta`, held to the limits of the config of `root`.
#[must_use]
pub fn root_log(root: &Path, meta: &Path) -> Log {
    automation_log(
        meta,
        ob_config::read_root_text(&root.join("config.yml")),
        |text| ob_config::parse_yaml(text, "config.yml").ok(),
    )
}

#[cfg(test)]
mod tests;
