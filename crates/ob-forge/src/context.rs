//! The PR context bundle: its threads, reviews, checks and merge facts.

use serde::{Deserialize, Serialize};

use crate::checks::{CheckBucket, RunIds};

/// Bundle layout version; a stored bundle of another version reads as none.
pub const CONTEXT_VERSION: u64 = 4;

/// One comment of a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextComment {
    /// Node id.
    pub id: String,
    /// Login, `ghost` when the account is gone.
    pub author: String,
    /// GitHub's account type is `Bot`.
    pub bot: bool,
    /// The text.
    pub body: String,
    /// When written.
    pub created_at: String,
    /// When last edited.
    pub updated_at: String,
}

/// An unresolved review thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextThread {
    /// The id `overbridge pr reply|resolve` takes.
    pub id: String,
    /// File.
    pub path: String,
    /// Line, or the original line when the code moved.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub line: Option<u64>,
    /// The diff no longer has the line.
    pub outdated: bool,
    /// The diff hunk of the first comment.
    pub hunk: String,
    /// Who started it.
    pub author: String,
    /// Whether that was a bot.
    pub bot: bool,
    /// The commit the first comment was made on.
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub commit: String,
    /// Its comments, oldest first.
    pub comments: Vec<ContextComment>,
}

/// A submitted review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextReview {
    /// Node id.
    pub id: String,
    /// Login.
    pub author: String,
    /// Bot account.
    pub bot: bool,
    /// `APPROVED`, `CHANGES_REQUESTED`, `COMMENTED`, ...
    pub state: String,
    /// The text.
    pub body: String,
    /// When submitted.
    pub submitted_at: String,
    /// The commit reviewed, empty when GitHub names none.
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub commit: String,
}

/// A failing check, with its log tail when it could be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailingCheck {
    /// Check name.
    pub name: String,
    /// Its state.
    pub state: String,
    /// Where to read it.
    pub link: String,
    /// The last lines of the failing step.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub log_tail: Option<String>,
    /// Why the log could not be read.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub log_error: Option<String>,
}

/// A check as `pr status` groups them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextCheck {
    /// Check name.
    pub name: String,
    /// Its bucket.
    pub bucket: CheckBucket,
    /// Where to read it.
    pub link: String,
}

/// A reviewer a review is still asked of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextReviewer {
    /// A user or bot login, or a team's name.
    pub login: String,
    /// Bot account.
    pub bot: bool,
}

/// What a merge of the base into the head would do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictFacts {
    /// False when the commits are not in the clone, so nothing below was measured.
    pub known: bool,
    /// Commits the base has that the head lacks.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub behind: Option<u64>,
    /// Commits the head has that the base lacks.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ahead: Option<u64>,
    /// A merge would conflict.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub conflicts: Option<bool>,
    /// The files it would conflict in.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub files: Option<Vec<String>>,
    /// Why nothing was measured.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reason: Option<String>,
}

/// A PR's context bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrContext {
    /// Layout version, [`CONTEXT_VERSION`].
    #[serde(rename = "v")]
    pub version: u64,
    /// `owner/name`.
    pub slug: String,
    /// PR number.
    pub pr: u64,
    /// Title.
    pub title: String,
    /// `OPEN`, `CLOSED` or `MERGED`.
    pub state: String,
    /// Web address.
    pub url: String,
    /// Head commit.
    pub head_sha: String,
    /// Base branch.
    pub base_ref: String,
    /// The base commit the conflict facts were measured against.
    pub base_sha: String,
    /// `MERGEABLE`, `CONFLICTING` or `UNKNOWN`.
    pub mergeable: String,
    /// GitHub's merge state.
    pub merge_state_status: String,
    /// `SUCCESS`, `FAILURE`, `PENDING` or `NONE`.
    pub checks: String,
    /// The PR's own `updatedAt`.
    pub updated_at: String,
    /// When this was read (ms since the epoch).
    pub built_at: u64,
    /// Head sha plus the newest thread, comment and review time.
    pub key: String,
    /// Unresolved threads.
    pub threads: Vec<ContextThread>,
    /// Submitted reviews.
    pub reviews: Vec<ContextReview>,
    /// Reviews requested and not yet given.
    pub requested: Vec<ContextReviewer>,
    /// Every check of the last commit.
    pub rows: Vec<ContextCheck>,
    /// The failed checks, with logs.
    pub failing: Vec<FailingCheck>,
    /// Behind, ahead and conflicts.
    pub conflict: ConflictFacts,
    /// What GitHub's page size cut short.
    pub truncated: Vec<String>,
}

/// A served bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextOk {
    /// Always true.
    pub ok: bool,
    /// The bundle.
    pub bundle: PrContext,
    /// How old it is.
    pub age_ms: u64,
    /// Served though stale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale: Option<bool>,
    /// Why it may be older than it looks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// No bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContextFailed {
    /// Always false.
    pub ok: bool,
    /// Why.
    pub reason: String,
    /// The rate-limit gate refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
}

/// What `get` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum ContextReply {
    /// A bundle, fresh or stale.
    Ok(Box<ContextOk>),
    /// None could be served.
    Failed(ContextFailed),
}

/// Where a check's log is: one job, or a whole run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogTarget {
    /// An Actions job id.
    Job(String),
    /// An Actions run id.
    Run(String),
}

impl From<&RunIds> for LogTarget {
    /// The job's log, else the whole run's.
    fn from(ids: &RunIds) -> Self {
        ids.job
            .clone()
            .map_or_else(|| Self::Run(ids.run.clone()), Self::Job)
    }
}
