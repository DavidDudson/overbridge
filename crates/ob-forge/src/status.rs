//! The status of a PR and the local facts it is judged with.

use ob_prlist::Bots;
use regress::Regex;
use serde::Serialize;

use crate::checks::{CheckBucket, FailClass};

/// Whether a watch holds the PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WatchState {
    /// Being watched.
    Watching,
    /// Paused.
    Paused,
    /// Not watched.
    None,
}

/// Local facts the status needs besides the bundle.
pub struct StatusFacts<'a> {
    /// The repo name `overbridge` commands take.
    pub repo: &'a str,
    /// Checks that gate a merge (`ci.gates`).
    pub gates: Option<&'a Regex>,
    /// Reruns spent on a check for this commit.
    pub reruns_spent: &'a dyn Fn(&str) -> u32,
    /// Watch state.
    pub watch: WatchState,
    /// This worktree's HEAD, when its branch is the PR's claimed one.
    pub local_head: Option<&'a str>,
    /// The read was asked to go to GitHub (`--fresh`): a refresh cannot improve it.
    pub fresh: bool,
    /// Age of the bundle.
    pub age_ms: u64,
    /// Why the bundle may be older than it looks.
    pub note: Option<&'a str>,
    /// The review bots.
    pub bots: Bots,
}

impl std::fmt::Debug for StatusFacts<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("StatusFacts")
            .field("repo", &self.repo)
            .field("watch", &self.watch)
            .field("local_head", &self.local_head)
            .field("fresh", &self.fresh)
            .field("age_ms", &self.age_ms)
            .field("note", &self.note)
            .finish_non_exhaustive()
    }
}

/// An unresolved thread, short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusThread {
    /// Thread id.
    pub id: String,
    /// File.
    pub path: String,
    /// Line.
    pub line: Option<u64>,
    /// Outdated.
    pub outdated: bool,
    /// First line of the first comment.
    pub first: String,
}

/// The one step to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NextAction {
    /// Nothing.
    None,
    /// Merge the base in.
    MergeMain,
    /// Push.
    Push,
    /// Rerun a check.
    Rerun,
    /// Fix CI.
    FixCi,
    /// Resolve bot feedback.
    ResolveFeedback,
    /// Address a human review.
    AddressReview,
    /// Read again.
    Refresh,
    /// Check by hand.
    Verify,
    /// Wait.
    Wait,
    /// Nothing outstanding.
    Ready,
}

/// The next step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusNext {
    /// What kind.
    pub action: NextAction,
    /// The exact command or skill; empty when nothing is to be done.
    pub command: String,
    /// Why.
    pub why: String,
}

/// Base facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusBase {
    /// Base branch.
    #[serde(rename = "ref")]
    pub ref_: String,
    /// Whether conflicts were measured.
    pub known: bool,
    /// Commits behind.
    pub behind: Option<u64>,
    /// Commits ahead.
    pub ahead: Option<u64>,
    /// Conflicts.
    pub conflicts: Option<bool>,
    /// Conflicting files.
    pub files: Vec<String>,
}

/// A failed check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusFailed {
    /// Name.
    pub name: String,
    /// Class.
    pub class: FailClass,
    /// Link.
    pub link: String,
    /// Last lines of the log.
    pub log_tail: Option<String>,
    /// Reruns left.
    pub reruns_left: u32,
}

/// A gating check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusGate {
    /// Name.
    pub name: String,
    /// Bucket.
    pub bucket: CheckBucket,
}

/// Checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusChecks {
    /// Rolled-up state.
    pub rollup: String,
    /// Failed checks.
    pub failed: Vec<StatusFailed>,
    /// Gating checks.
    pub gates: Vec<StatusGate>,
    /// Pending checks that do not gate.
    pub pending: Vec<String>,
    /// How many passed.
    pub passed: usize,
}

/// Unresolved threads by who started them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusThreads {
    /// By bots.
    pub bot: Vec<StatusThread>,
    /// By people.
    pub human: Vec<StatusThread>,
}

/// A review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusReview {
    /// Who.
    pub author: String,
    /// Bot account.
    pub bot: bool,
    /// State.
    pub state: String,
}

/// Reviews.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusReviews {
    /// Requested and not yet given.
    pub in_flight: Vec<String>,
    /// The newest of each author.
    pub latest: Vec<StatusReview>,
}

/// The status of a PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrStatus {
    /// `owner/name#n`.
    pub pr: String,
    /// Title.
    pub title: String,
    /// Web address.
    pub url: String,
    /// State.
    pub state: String,
    /// Head commit.
    pub head: String,
    /// Merge state.
    pub merge_state_status: String,
    /// Base facts.
    pub base: StatusBase,
    /// This worktree's HEAD is the PR's head; none when it does not hold the PR's branch.
    pub pushed: Option<bool>,
    /// Checks.
    pub checks: StatusChecks,
    /// Unresolved threads.
    pub threads: StatusThreads,
    /// Reviews.
    pub reviews: StatusReviews,
    /// Watch state.
    pub watch: WatchState,
    /// Age of the bundle.
    pub age_seconds: u64,
    /// What GitHub's page size cut short.
    pub truncated: Vec<String>,
    /// The next step.
    pub next: StatusNext,
    /// Why the bundle may be older than it looks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}
