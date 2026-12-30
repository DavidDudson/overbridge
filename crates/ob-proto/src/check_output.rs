//! What a failed `overbridge check` run left to read: the places its output named and its last lines.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::extra::Extra;

/// Runs kept for each workspace.
pub const KEPT: usize = 20;

/// One place a run's output named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckProblem {
    /// From the root of the repo's worktree.
    pub path: String,
    pub line: u32,
    pub message: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One failed run, secrets blanked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckOutput {
    /// The `at` of the run's history record.
    pub at: u64,
    pub repo: String,
    pub problems: Vec<CheckProblem>,
    /// The last lines the run printed.
    pub lines: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The folder of one workspace's runs under `meta`.
#[must_use]
pub fn folder(meta: &Path, ws: &str) -> PathBuf {
    let safe: String = ws
        .chars()
        .map(|letter| {
            if letter.is_ascii_alphanumeric() || matches!(letter, '_' | '@' | '-') {
                letter
            } else {
                '_'
            }
        })
        .collect();

    meta.join("check-output").join(safe)
}

/// The file of the run that ended at `at`.
#[must_use]
pub fn file(meta: &Path, ws: &str, at: u64) -> PathBuf {
    folder(meta, ws).join(format!("{at}.json"))
}
