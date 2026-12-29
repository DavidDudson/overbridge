//! What has to happen next to a PR, from what GitHub says about it.

/// Declared in list order: what needs the user first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    Conflict,
    Failing,
    /// Changes requested or a human thread is open.
    Changes,
    Behind,
    Draft,
    /// Checks are running.
    Running,
    /// Waiting on a review.
    Review,
    Ready,
    /// In the merge queue.
    Queued,
    Merged,
}

/// What [`stage_of`] reads of a PR row. The default is a PR nothing is known about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags of a PR row, not states"
)]
pub struct StageFacts<'a> {
    pub merged: bool,
    pub queued: bool,
    pub draft: bool,
    /// A repo gate blocks the merge.
    pub gated: bool,
    /// Unresolved threads people opened that the user has to answer.
    pub human_threads: u64,
    /// `CONFLICTING` is a merge conflict.
    pub mergeable: Option<&'a str>,
    /// GitHub's `mergeStateStatus`.
    pub merge_state: Option<&'a str>,
    pub ci: Option<&'a str>,
    /// GitHub's `reviewDecision`.
    pub decision: Option<&'a str>,
    /// The workspace on the PR is not idle, so requested changes do not stage it.
    pub busy: bool,
}

impl Stage {
    pub const ALL: [Self; 10] = [
        Self::Conflict,
        Self::Failing,
        Self::Changes,
        Self::Behind,
        Self::Draft,
        Self::Running,
        Self::Review,
        Self::Ready,
        Self::Queued,
        Self::Merged,
    ];

    /// As the cache and the goldens spell it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Conflict => "conflict",
            Self::Failing => "failing",
            Self::Changes => "changes",
            Self::Behind => "behind",
            Self::Draft => "draft",
            Self::Running => "running",
            Self::Review => "review",
            Self::Ready => "ready",
            Self::Queued => "queued",
            Self::Merged => "merged",
        }
    }

    /// Section heading.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Conflict => "Conflicting",
            Self::Failing => "Checks failing",
            Self::Changes => "Changes requested",
            Self::Behind => "Behind base",
            Self::Draft => "Draft",
            Self::Running => "Checks running",
            Self::Review => "Needs review",
            Self::Ready => "Ready to merge",
            Self::Queued => "Merge queue",
            Self::Merged => "Merged",
        }
    }
}

/// The first stage that applies. Merged and queued win over everything; auto-merge does not, since it cannot finish while the PR
/// is red, conflicting or blocked.
#[must_use]
pub fn stage_of(pr: StageFacts<'_>) -> Stage {
    let conflicted = pr.mergeable == Some("CONFLICTING") || pr.merge_state == Some("DIRTY");
    let asked = pr.decision == Some("CHANGES_REQUESTED") || pr.human_threads > 0;

    if pr.merged {
        Stage::Merged
    } else if pr.queued {
        Stage::Queued
    } else if conflicted {
        Stage::Conflict
    } else if pr.ci == Some("failure") {
        Stage::Failing
    } else if asked && !pr.busy {
        Stage::Changes
    } else if pr.merge_state == Some("BEHIND") {
        Stage::Behind
    } else if pr.draft {
        Stage::Draft
    } else if pr.ci == Some("pending") {
        Stage::Running
    } else if asked
        || pr.decision == Some("REVIEW_REQUIRED")
        || pr.merge_state == Some("BLOCKED")
        || pr.gated
    {
        Stage::Review
    } else {
        Stage::Ready
    }
}

/// What a row's stage lets the user do to the PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrAction {
    Merge,
    Ready,
    Update,
    Rerun,
    Auto,
    NoAuto,
}

impl PrAction {
    /// As the goldens spell it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Ready => "ready",
            Self::Update => "update",
            Self::Rerun => "rerun",
            Self::Auto => "auto",
            Self::NoAuto => "no-auto",
        }
    }
}

#[must_use]
pub fn actions_of(facts: StageFacts<'_>, auto_merge: bool) -> Vec<PrAction> {
    let stage = stage_of(facts);
    // changes a busy workspace holds back from the stage still keep auto-merge off
    let asked_while_busy =
        facts.busy && (facts.decision == Some("CHANGES_REQUESTED") || facts.human_threads > 0);
    let auto = if auto_merge {
        Some(PrAction::NoAuto)
    } else {
        (!asked_while_busy && matches!(stage, Stage::Running | Stage::Review | Stage::Ready))
            .then_some(PrAction::Auto)
    };

    [
        (stage == Stage::Ready).then_some(PrAction::Merge),
        (stage == Stage::Behind).then_some(PrAction::Update),
        (stage == Stage::Failing).then_some(PrAction::Rerun),
        (facts.draft && !facts.merged).then_some(PrAction::Ready),
        auto,
    ]
    .into_iter()
    .flatten()
    .collect()
}
