//! A PR's checks as rows, and how a failed one is classed.

use ob_forge::{CheckBucket, CheckRow};
use serde_json::Value;

use crate::query::str_of;

/// A check state in its bucket: anything not finished is pending.
#[must_use]
pub fn bucket_of(state: &str) -> CheckBucket {
    match state {
        "SUCCESS" => CheckBucket::Pass,
        "SKIPPED" | "NEUTRAL" => CheckBucket::Skipping,
        "FAILURE" | "ERROR" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => {
            CheckBucket::Fail
        }
        "CANCELLED" => CheckBucket::Cancel,
        _ => CheckBucket::Pending,
    }
}

/// One status-check rollup context, a check run or a commit status.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Context {
    /// Check run name.
    pub name: Option<String>,
    /// Commit status name.
    pub context: Option<String>,
    /// Check run status.
    pub status: Option<String>,
    /// Check run conclusion.
    pub conclusion: Option<String>,
    /// Commit status state.
    pub state: Option<String>,
    /// Check run link.
    pub details_url: Option<String>,
    /// Commit status link.
    pub target_url: Option<String>,
    /// When the run started.
    pub started_at: Option<String>,
    /// When the run finished.
    pub completed_at: Option<String>,
}

impl Context {
    /// A reply node as a context.
    #[must_use]
    pub fn from_node(number: &Value) -> Self {
        let text = |key: &str| str_of(number, key).map(str::to_owned);
        Self {
            name: text("name"),
            context: text("context"),
            status: text("status"),
            conclusion: text("conclusion"),
            state: text("state"),
            details_url: text("detailsUrl"),
            target_url: text("targetUrl"),
            started_at: text("startedAt"),
            completed_at: text("completedAt"),
        }
    }

    fn key(&self) -> &str {
        self.name
            .as_deref()
            .or(self.context.as_deref())
            .unwrap_or("")
    }

    /// A queued run has no start yet, yet it is newer than every run that has one.
    fn start(&self) -> &str {
        match (&self.started_at, &self.status) {
            (Some(text), _) => text,
            (None, Some(st)) if st != "COMPLETED" => "~",
            _ => "",
        }
    }
}

/// One context as a row: a check run's conclusion once it has one, else its status; a commit status's state.
#[must_use]
pub fn row_of(context: &Context) -> CheckRow {
    let state = match context.status.as_deref() {
        None => context.state.clone().unwrap_or_else(|| "PENDING".into()),
        Some("COMPLETED") => context
            .conclusion
            .clone()
            .unwrap_or_else(|| "COMPLETED".into()),
        Some(text) => text.to_owned(),
    };
    CheckRow {
        name: context.key().to_owned(),
        bucket: bucket_of(&state),
        state,
        link: context
            .details_url
            .clone()
            .or_else(|| context.target_url.clone())
            .unwrap_or_default(),
    }
}

/// One context per check name, the newest run kept, in the order the names first appear: a re-run leaves the failed run in the rollup too.
#[must_use]
pub fn newest_per_name(contexts: Vec<Context>) -> Vec<Context> {
    let mut kept: Vec<Context> = Vec::new();
    for context in contexts {
        match kept.iter().position(|known| known.key() == context.key()) {
            Some(index) => {
                if let Some(slot) = kept.get_mut(index)
                    && slot.start() <= context.start()
                {
                    *slot = context;
                }
            }
            None => kept.push(context),
        }
    }
    kept
}
