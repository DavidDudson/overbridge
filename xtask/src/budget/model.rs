use std::collections::BTreeSet;
use std::str::FromStr;
use std::time::Duration;

use serde::Deserialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub(crate) enum BudgetError {
    #[error("{0}")]
    Usage(String),
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("arch/budget.toml: {0}")]
    Budget(Box<toml::de::Error>),
    #[error("{command}: {detail}")]
    Cargo { command: String, detail: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Mode {
    /// Print the numbers and breaches, exit 0.
    Report,
    /// Exit 1 on a breach.
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct Budget {
    /// For crate counts and the proc-macro list.
    pub(crate) mode: Mode,
    /// Report-only until CI numbers set the cap: wall time is noisy on shared runners.
    #[serde(default = "report")]
    pub(crate) time_mode: Mode,
    /// Unique `name version` crates, workspace members left out.
    pub(crate) max_unique_crates: usize,
    /// Before the tolerance.
    pub(crate) max_check_seconds: u64,
    /// Slack on the time limit, for runner noise.
    pub(crate) tolerance_percent: u64,
    pub(crate) proc_macro_allow: BTreeSet<String>,
    /// Budgeted apart so a toolkit does not use up the server's headroom.
    #[serde(default)]
    pub(crate) gui: GuiBudget,
}

/// Listed crates leave the core count, proc-macro list and timed check; their whole graph counts against these. Empty:
/// no GUI crate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct GuiBudget {
    /// Workspace members that depend on the toolkit.
    #[serde(default)]
    pub(crate) crates: BTreeSet<String>,
    /// `name version` pairs, workspace members left out.
    #[serde(default)]
    pub(crate) max_unique_crates: usize,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckTimes(pub(crate) Vec<Duration>);

impl CheckTimes {
    /// Upper middle for an even count.
    pub(crate) fn median(&self) -> Option<Duration> {
        let mut sorted = self.0.clone();
        sorted.sort();
        sorted.get(sorted.len() / 2).copied()
    }

    /// The noise floor of this measurement.
    pub(crate) fn spread(&self) -> Duration {
        let slowest = self.0.iter().max().copied().unwrap_or_default();
        let fastest = self.0.iter().min().copied().unwrap_or_default();
        slowest.saturating_sub(fastest)
    }
}

/// Unique crates outside the workspace and the proc-macros among them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Graph {
    pub(crate) unique_crates: usize,
    pub(crate) proc_macros: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Measured {
    pub(crate) unique_crates: usize,
    pub(crate) proc_macros: BTreeSet<String>,
    /// `None` when timing was skipped.
    pub(crate) check: Option<CheckTimes>,
    /// `None` when no GUI crate is listed.
    pub(crate) gui: Option<Graph>,
}
