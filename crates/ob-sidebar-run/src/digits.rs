//! The hotkey number each workspace card shows, published for the `@prs` panel (`publishDigits` of the old `src/digits.ts`).

use std::fs;
use std::path::PathBuf;

use ob_fs::write_atomic;
use ob_sidebar::{Entry, Section};

/// The file the numbers go to, under the meta dir.
const FILE: &str = "sidebar-digits.json";

/// Workspace names to their numbers as a JSON object: the list in order, from 1, with the orchestration tabs left out.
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

/// Writes the numbers of the focused sidebar's list, only when they changed.
#[derive(Debug)]
pub struct Digits {
    file: PathBuf,
}

impl Digits {
    /// The writer for the meta dir `meta`.
    #[must_use]
    pub fn new(meta: &std::path::Path) -> Self {
        Self {
            file: meta.join(FILE),
        }
    }

    /// Publish `list`'s numbers. A failed write leaves the old file: the numbers are a courtesy to another pane.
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
