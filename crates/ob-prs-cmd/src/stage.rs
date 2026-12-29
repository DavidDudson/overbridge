//! Which actions a row's stage allows.

use ob_prlist::StageFacts;

use crate::row::PrRow;

pub use ob_prlist::Stage;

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
pub fn stage_of(pr: &PrRow) -> Stage {
    ob_prlist::stage_of(StageFacts {
        merged: PrRow::flag(pr.merged),
        queued: PrRow::flag(pr.queued),
        draft: pr.draft,
        gated: PrRow::flag(pr.gated),
        human_threads: pr.human_threads.unwrap_or(0),
        mergeable: pr.mergeable.as_deref(),
        merge_state: pr.merge_state.as_deref(),
        ci: pr.ci.as_deref(),
        decision: pr.decision.as_deref(),
        busy: PrRow::flag(pr.busy),
    })
}

/// Changes a busy workspace holds back from the stage still keep auto-merge off.
fn asked_while_busy(pr: &PrRow) -> bool {
    PrRow::flag(pr.busy)
        && (pr.decision.as_deref() == Some("CHANGES_REQUESTED")
            || pr.human_threads.unwrap_or(0) > 0)
}

#[must_use]
pub fn actions_of(pr: &PrRow) -> Vec<PrAction> {
    let stage = stage_of(pr);
    let mut out = Vec::new();

    if stage == Stage::Ready {
        out.push(PrAction::Merge);
    }

    if stage == Stage::Behind {
        out.push(PrAction::Update);
    }

    if stage == Stage::Failing {
        out.push(PrAction::Rerun);
    }

    if pr.draft && !PrRow::flag(pr.merged) {
        out.push(PrAction::Ready);
    }

    if PrRow::flag(pr.auto_merge) {
        out.push(PrAction::NoAuto);
    } else if !asked_while_busy(pr)
        && matches!(stage, Stage::Running | Stage::Review | Stage::Ready)
    {
        out.push(PrAction::Auto);
    }

    out
}
