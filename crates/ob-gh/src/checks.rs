//! A PR's checks as rows, and how a failed one is classed (ports of `src/pr-checks.ts` and `src/ci-checks.ts`).

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::query::str_of;

/// `gh pr checks`'s buckets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckBucket {
    /// Succeeded.
    Pass,
    /// Failed.
    Fail,
    /// Not finished.
    Pending,
    /// Skipped or neutral.
    Skipping,
    /// Cancelled.
    Cancel,
}

/// One check as `gh pr checks --json name,state,bucket,link` prints it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRow {
    /// Check name.
    pub name: String,
    /// Conclusion once it has one, else status.
    pub state: String,
    /// The bucket of `state`.
    pub bucket: CheckBucket,
    /// Where to read it.
    pub link: String,
}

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

/// Reruns of one check on one commit before its failure is reported as real.
pub const RERUN_BUDGET: u32 = 2;

/// How a failed check is classed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FailClass {
    /// Its log reads as infrastructure: worth a rerun.
    Infra,
    /// A real failure.
    Fail,
    /// A cancelled run.
    Cancel,
}

const INFRA_PATTERNS: [&str; 8] = [
    r"(?i)\bETIMEDOUT\b|\bECONNRESET\b|\bECONNREFUSED\b|\bEAI_AGAIN\b|socket hang up",
    r"(?i)\b(?:HTTP/[\d.]+\s+|status(?: code)?:?\s*|error:?\s*)5\d\d\b",
    r"(?i)\b50[234]\s+(?:Bad Gateway|Service Unavailable|Gateway Time-?out)",
    r"(?i)the runner has received a shutdown signal|lost communication with the server|runner .* (?:was )?(?:lost|disconnected)",
    r"(?i)operation was canceled|the job was canceled because",
    r"(?i)API rate limit exceeded|secondary rate limit",
    r"(?i)Unable to (?:download|resolve|connect)|Could not resolve host|Temporary failure in name resolution|TLS handshake timeout",
    r"(?i)No space left on device",
];

static INFRA: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    INFRA_PATTERNS
        .iter()
        .filter_map(|pattern| Regex::new(pattern).ok())
        .collect()
});

/// Whether a failed check's log tail reads as infrastructure rather than this branch's code. Conservative: no match is `fail`.
#[must_use]
pub(crate) fn looks_infra(tail: &str) -> bool {
    INFRA.iter().any(|re| re.is_match(tail))
}

/// The class of a failed row: `cancel` for a cancelled run, `infra` when its log tail looks like it, else `fail`.
#[must_use]
pub(crate) fn classify(bucket: CheckBucket, tail: &str) -> FailClass {
    if bucket == CheckBucket::Cancel {
        FailClass::Cancel
    } else if looks_infra(tail) {
        FailClass::Infra
    } else {
        FailClass::Fail
    }
}

/// The Actions run and job ids in a check's link (`…/actions/runs/<run>/job/<job>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunIds {
    /// Run id.
    pub run: String,
    /// Job id, when the link names one.
    pub job: Option<String>,
}

static RUN_LINK: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"/actions/runs/(\d+)(?:/jobs?/(\d+))?").ok());

/// The ids in `link`; none for any other link.
#[must_use]
pub fn run_ids(link: &str) -> Option<RunIds> {
    let caps = RUN_LINK.as_ref()?.captures(link)?;
    Some(RunIds {
        run: caps.get(1)?.as_str().to_owned(),
        job: caps.get(2).map(|matched| matched.as_str().to_owned()),
    })
}
