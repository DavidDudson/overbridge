//! What one line of the log says.

use std::time::{SystemTime, UNIX_EPOCH};

use ob_ids::{RepoName, WorkspaceName};
use ob_shellview::redact_message;
use ob_units::{Count, Millis};
use serde::{Deserialize, Serialize};

const TARGET_CHARS: usize = 120;
const REASON_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Done,
    Failed,
    Skipped,
    /// A scan that found nothing to do.
    #[serde(rename = "no-op")]
    NoOp,
}

impl Outcome {
    pub const ALL: [Self; 4] = [Self::Done, Self::Failed, Self::Skipped, Self::NoOp];

    /// The word on disk and on the command line.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::NoOp => "no-op",
        }
    }
}

/// What a producer hands the writer. `trigger` and `action` are names from the code, never typed text; `target` and
/// `reason` are redacted and cut before they are stored.
#[derive(Debug, Clone, Copy)]
pub struct Record<'a> {
    /// The scheduler or event that ran it, such as `watch`.
    pub trigger: &'static str,
    /// Such as `merge`.
    pub action: &'static str,
    pub outcome: Outcome,
    pub workspace: Option<&'a WorkspaceName>,
    pub repo: Option<&'a RepoName>,
    /// Such as `PR #12`.
    pub target: Option<&'a str>,
    /// Why, in a few words.
    pub reason: &'a str,
}

/// One stored entry, and one row of a page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Epoch milliseconds; the last time of a collapsed run.
    pub at: u64,
    /// Unique among entries, to order and page those of one millisecond.
    pub id: String,
    pub trigger: String,
    pub action: String,
    pub outcome: Outcome,
    #[serde(default, rename = "ws", skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub reason: String,
    /// The first time of a collapsed run of no-op scans.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<u64>,
    /// How many scans the run holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
}

impl Entry {
    pub(crate) fn new(record: &Record<'_>, at: Millis, id: String) -> Self {
        let idle = record.outcome == Outcome::NoOp;

        Self {
            at: u64::from(at),
            id,
            trigger: record.trigger.to_owned(),
            action: record.action.to_owned(),
            outcome: record.outcome,
            workspace: record.workspace.map(ToString::to_string),
            repo: record.repo.map(ToString::to_string),
            target: record.target.map(|text| clean(text, TARGET_CHARS)),
            reason: clean(record.reason, REASON_CHARS),
            first: idle.then(|| u64::from(at)),
            count: idle.then_some(1),
        }
    }

    /// When it started: a run's first scan, else its own time. It orders pages and never moves.
    pub(crate) fn began(&self) -> u64 {
        self.first.unwrap_or(self.at)
    }

    /// How many scans this stands for.
    #[must_use]
    pub fn times(&self) -> Count {
        Count::from(self.count.unwrap_or(1))
    }

    /// What makes two no-op scans the same run, whatever they found.
    pub(crate) fn subject(&self) -> String {
        [
            Some(&self.trigger),
            Some(&self.action),
            self.workspace.as_ref(),
            self.repo.as_ref(),
            self.target.as_ref(),
        ]
        .map(|part| part.map_or("", String::as_str))
        .join("\u{1f}")
    }
}

fn clean(text: &str, chars: usize) -> String {
    redact_message(text).chars().take(chars).collect()
}

pub(crate) fn now() -> Millis {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();

    Millis::from(u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}
