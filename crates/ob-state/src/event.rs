//! The events that move the machine.

use serde::{Deserialize, Serialize};

use crate::model::{Blocker, PendingKind};

/// Everything that can happen to a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Event {
    /// The agent hook.
    Hook(Hook),
    /// The `phase` command and the review panel.
    Phase(PhaseEvent),
    /// The check queue.
    Check(CheckEvent),
    /// What GitHub says of the claimed PR.
    Gh(GhEvent),
    /// The watch.
    Watch(WatchEvent),
    /// A mark of a request, proposal or review that waits on the user.
    Mark(MarkEvent),
    /// The user acted.
    User(UserEvent),
}

/// An agent hook event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Hook {
    /// A session began.
    SessionStart,
    /// A tool call began.
    Working {
        /// The call.
        action: Option<String>,
    },
    /// The turn ended.
    Stopped,
    /// The agent blocked on the user.
    Blocked {
        /// On what.
        on: Blocker,
    },
    /// The agent got its answer and went on.
    Resumed,
    /// The turn ended with background shells running.
    Background,
    /// The session ended.
    SessionEnd {
        /// Work is left unsaved.
        unsaved: bool,
    },
}

/// A phase the agent records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PhaseSet {
    /// Designing.
    Planning,
    /// Coding.
    Implementing,
    /// The review panel.
    MobReview,
    /// Opening the PR.
    Shipping,
}

/// A phase event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PhaseEvent {
    /// `overbridge phase <phase>`.
    Set(PhaseSet),
    /// `overbridge phase --clear`.
    Clear,
    /// The review panel found things to fix.
    ReviewFindings {
        /// How many.
        count: u32,
    },
    /// The review panel found nothing, or its fixes are done.
    ReviewClean,
}

/// A check queue event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckEvent {
    /// Entered the queue.
    Queued {
        /// Checks in front.
        ahead: u32,
    },
    /// Began to run.
    Started {
        /// The command group.
        group: Option<String>,
    },
    /// Passed.
    Passed,
    /// Failed.
    Failed {
        /// The command group.
        group: Option<String>,
    },
}

/// A CI fact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CiEvent {
    /// Waiting for a runner.
    Queued,
    /// Running.
    Running {
        /// Checks finished.
        done: u32,
        /// Checks in all.
        total: u32,
    },
    /// Failed.
    Failed {
        /// The failing checks.
        failing: Vec<String>,
    },
    /// Passed.
    Green,
}

/// A GitHub fact about the claimed PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GhEvent {
    /// A PR was opened.
    PrOpened {
        /// As a draft.
        draft: bool,
    },
    /// The draft was marked ready.
    Ready,
    /// A CI fact.
    Ci(CiEvent),
    /// A review was requested.
    ReviewRequested {
        /// From whom.
        who: Option<String>,
    },
    /// A reviewer asked for changes.
    ChangesRequested,
    /// A reviewer approved.
    Approved,
    /// A conflict with the base appeared.
    Conflicted,
    /// The PR fell behind the base.
    Behind,
    /// The PR can merge.
    Mergeable,
    /// The PR entered the merge queue.
    MergeQueued,
    /// The PR merged.
    Merged,
    /// The PR closed unmerged.
    Closed,
    /// How many layers of the stack are open.
    Layers {
        /// The count.
        open: u32,
    },
}

/// A watch event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WatchEvent {
    /// The watch took the PR.
    Enrolled,
    /// Paused.
    Paused,
    /// Resumed.
    Resumed,
    /// The agent was nudged.
    Nudged,
    /// The nudges are used up.
    Exhausted {
        /// What is wrong.
        what: String,
    },
    /// What was wrong changed, so the watch tries again.
    Recovered,
    /// The watch dropped the PR.
    Dropped,
}

/// A count of items that wait on the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MarkEvent {
    /// The count of one kind is now `count`; zero clears it.
    Set {
        /// Which kind.
        kind: PendingKind,
        /// How many.
        count: u32,
        /// A short reason.
        detail: Option<String>,
    },
}

/// A user action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UserEvent {
    /// The user dealt with a pending item of this kind.
    Resolved {
        /// Which kind.
        kind: PendingKind,
    },
}
