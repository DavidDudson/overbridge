//! Budget file, measurements and errors.

use std::collections::BTreeSet;
use std::str::FromStr;
use std::time::Duration;

use serde::Deserialize;
use thiserror::Error;

/// Why the gate could not run.
#[derive(Debug, Error)]
pub(crate) enum BudgetError {
    /// Bad command line.
    #[error("{0}")]
    Usage(String),
    /// A file or stream failed.
    #[error("{path}: {source}")]
    Io {
        /// What was being read or written.
        path: String,
        /// The cause.
        source: std::io::Error,
    },
    /// `arch/budget.toml` did not parse.
    #[error("arch/budget.toml: {0}")]
    Budget(Box<toml::de::Error>),
    /// A cargo child failed.
    #[error("{command}: {detail}")]
    Cargo {
        /// The command line.
        command: String,
        /// Exit status or spawn error.
        detail: String,
    },
}

/// Whether a broken budget fails the job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Mode {
    /// Print the numbers and the breaches, exit 0.
    Report,
    /// Exit 1 on a breach.
    Block,
}

/// The contents of `arch/budget.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct Budget {
    /// Whether a breach of the crate counts or the proc-macro list fails the job.
    pub(crate) mode: Mode,
    /// Whether a slow clean check fails the job. Wall time is noisy on shared runners, so it stays
    /// report-only until the CI numbers set the cap.
    #[serde(default = "report")]
    pub(crate) time_mode: Mode,
    /// Most unique `name version` crates in `cargo tree`, workspace members left out.
    pub(crate) max_unique_crates: usize,
    /// Most seconds a clean `cargo check` may take, before the tolerance.
    pub(crate) max_check_seconds: u64,
    /// Slack on the time limit, for runner noise.
    pub(crate) tolerance_percent: u64,
    /// The only proc-macro crates allowed in the graph.
    pub(crate) proc_macro_allow: BTreeSet<String>,
    /// The GUI crates, budgeted apart so a toolkit does not use up the server's headroom.
    #[serde(default)]
    pub(crate) gui: GuiBudget,
}

/// The `[gui]` section: members whose dependency graph has its own caps.
///
/// Listed crates leave the core count, the core proc-macro list and the timed check; their own graph (the
/// listed crates and everything they pull in) is counted against these numbers. Empty: no GUI crate yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct GuiBudget {
    /// Workspace members that depend on the toolkit.
    #[serde(default)]
    pub(crate) crates: BTreeSet<String>,
    /// Most unique `name version` crates in their graph, workspace members left out.
    #[serde(default)]
    pub(crate) max_unique_crates: usize,
    /// The only proc-macro crates allowed in their graph.
    #[serde(default)]
    pub(crate) proc_macro_allow: BTreeSet<String>,
}

const fn report() -> Mode {
    Mode::Report
}

impl FromStr for Budget {
    type Err = BudgetError;

    fn from_str(text: &str) -> Result<Self, BudgetError> {
        toml::from_str(text).map_err(|source| BudgetError::Budget(Box::new(source)))
    }
}

/// Timed clean checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckTimes(pub(crate) Vec<Duration>);

impl CheckTimes {
    /// The middle run (the upper middle for an even count); `None` without runs.
    pub(crate) fn median(&self) -> Option<Duration> {
        let mut sorted = self.0.clone();
        sorted.sort();
        sorted.get(sorted.len() / 2).copied()
    }

    /// Slowest minus fastest run: the noise floor of this measurement.
    pub(crate) fn spread(&self) -> Duration {
        let slowest = self.0.iter().max().copied().unwrap_or_default();
        let fastest = self.0.iter().min().copied().unwrap_or_default();
        slowest.saturating_sub(fastest)
    }
}

/// A dependency graph's size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Graph {
    /// Unique `name version` crates outside the workspace.
    pub(crate) unique_crates: usize,
    /// Names of the proc-macro crates among them.
    pub(crate) proc_macros: BTreeSet<String>,
}

/// What one gate run saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Measured {
    /// Unique `name version` crates outside the workspace.
    pub(crate) unique_crates: usize,
    /// Names of the proc-macro crates among them.
    pub(crate) proc_macros: BTreeSet<String>,
    /// Clean-check times; `None` when timing was skipped.
    pub(crate) check: Option<CheckTimes>,
    /// The GUI graph; `None` when no GUI crate is listed.
    pub(crate) gui: Option<Graph>,
}
