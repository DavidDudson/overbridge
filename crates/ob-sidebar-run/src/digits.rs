//! The hotkey number on each workspace card, published for the `@prs` panel.

use std::fs;
use std::path::PathBuf;

use ob_fs::write_atomic;
use ob_sidebar::{Entry, Section};

/// Under the meta dir.
const FILE: &str = "sidebar-digits.json";

/// Workspace names to numbers as JSON: list order from 1, skipping orchestration tabs.
#[must_use]
pub fn digits_json(list: &[Entry]) -> String {
    let body: Vec<String> = list
        .iter()
        .filter(|entry| entry.section != Section::Orchestration)
        .enumerate()
        .map(|(index, entry)| {
            let name = serde_json::to_string(&entry.tab).unwrap_or_default();

            format!("{name}:{}", index.saturating_add(1))
        })
        .collect();

    format!("{{{}}}", body.join(","))
}

/// Writes only when the numbers changed.
#[derive(Debug)]
pub struct Digits {
    file: PathBuf,
}

impl Digits {
    #[must_use]
    pub fn new(meta: &std::path::Path) -> Self {
        Self {
            file: meta.join(FILE),
        }
    }

    /// A failed write keeps the old file.
    pub fn publish(&self, list: &[Entry]) {
        let next = digits_json(list);

        if fs::read_to_string(&self.file).is_ok_and(|current| current == next) {
            return;
        }

        if let Some(dir) = self.file.parent() {
            drop(fs::create_dir_all(dir));
        }

        drop(write_atomic(&self.file, next.as_bytes()));
    }
}
