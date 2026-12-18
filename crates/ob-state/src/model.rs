//! The regions and their states.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What blocks the agent on the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Blocker {
    /// A tool permission prompt.
    Permission,
    /// An `AskUserQuestion`.
    Question,
    /// An `ExitPlanMode` plan to approve.
    Plan,
}

/// The agent region.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Agent {
    /// No session has been seen.
    #[default]
    NoSession,
    /// Between turns.
    Idle,
    /// In a turn, with the call it is making.
    Working {
        /// The running call, when known.
        action: Option<String>,
    },
    /// Stopped, with background shells still running.
    Background,
    /// Blocked on the user.
    Blocked {
        /// What it waits on.
        on: Blocker,
    },
    /// The session ended.
    Ended {
        /// Uncommitted or unpushed work is left.
        unsaved: bool,
    },
}

/// A local check in the check queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckRun {
    /// Waiting in the queue behind `ahead` others.
    Queued {
        /// Checks in front of this one.
        ahead: u32,
    },
    /// Running.
    Running {
        /// The command group.
        group: Option<String>,
    },
    /// Failed.
    Failed {
        /// The command group.
        group: Option<String>,
    },
}

/// A mob-review panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewRun {
    /// The panel is running.
    Running,
    /// The panel found things to fix.
    Findings {
        /// How many.
        count: u32,
    },
}

/// The local phase region: what the agent's own lifecycle is at.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// None recorded.
    #[default]
    None,
    /// Designing.
    Planning,
    /// Coding.
    Implementing,
    /// A local check.
    Check {
        /// Where it is.
        run: CheckRun,
    },
    /// The review panel.
    MobReview {
        /// Where it is.
        run: ReviewRun,
    },
    /// Pushing and opening the PR.
    Shipping,
}

impl Phase {
    /// No phase is recorded.
    #[must_use]
    pub const fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

/// The CI region of the claimed PR.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ci {
    /// No run known.
    #[default]
    None,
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

/// The review region of the claimed PR.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Review {
    /// Not requested.
    #[default]
    None,
    /// Waiting on a reviewer.
    Awaiting {
        /// Who, when known.
        who: Option<String>,
    },
    /// A reviewer asked for changes.
    ChangesRequested,
    /// Approved.
    Approved,
}

/// The merge region of the claimed PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Merge {
    /// No PR.
    #[default]
    None,
    /// A draft.
    Draft,
    /// Open, no verdict yet.
    Open,
    /// Conflicts with the base.
    Conflicted,
    /// Behind the base.
    Behind,
    /// Ready to merge.
    Mergeable,
    /// In the merge queue.
    Queued,
    /// Merged.
    Merged,
    /// Closed without merging.
    Closed,
}

/// The watch region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Watch {
    /// Not watched.
    #[default]
    Off,
    /// Watched.
    Watching,
    /// Paused.
    Paused,
    /// The nudges are used up.
    Stuck,
}

/// What a pending item waits for the user to do. The order is the headline priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PendingKind {
    /// A tool permission.
    Permission,
    /// A question.
    Question,
    /// A plan to approve.
    PlanApproval,
    /// A request awaiting approval.
    Request,
    /// Comment or propose changes awaiting approval.
    CommentApproval,
    /// A local review ready to read.
    ReviewToRead,
    /// A failure nothing will fix without the user.
    StuckFailure,
}

impl PendingKind {
    /// The kind as the view-model writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Question => "question",
            Self::PlanApproval => "plan-approval",
            Self::Request => "request",
            Self::CommentApproval => "comment-approval",
            Self::ReviewToRead => "review-to-read",
            Self::StuckFailure => "stuck-failure",
        }
    }
}

/// One pending item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    /// How many items of this kind.
    pub count: u32,
    /// Epoch ms the first appeared.
    pub since: u64,
    /// A short specific reason.
    pub detail: Option<String>,
    /// A stuck failure the machine raised from a failed local check, which clears when the check is fixed.
    #[serde(default)]
    pub from_check: bool,
}

/// The state of one workspace.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct State {
    /// The agent region.
    pub agent: Agent,
    /// The local phase region.
    pub phase: Phase,
    /// The CI region.
    pub ci: Ci,
    /// The review region.
    pub review: Review,
    /// The merge region.
    pub merge: Merge,
    /// The watch region.
    pub watch: Watch,
    /// What waits on the user, by kind.
    pub pending: BTreeMap<PendingKind, Pending>,
    /// Open layers of the stack above or below.
    pub layers_open: u32,
    /// The phase a passing check returns to; set while a check is queued, running or failed.
    #[serde(skip_serializing_if = "Phase::is_none")]
    pub resume: Phase,
}
