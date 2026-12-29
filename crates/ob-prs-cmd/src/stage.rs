//! Which actions a row's stage allows.

use ob_prlist::StageFacts;

use crate::row::PrRow;

pub use ob_prlist::{PrAction, Stage};

fn facts(pr: &PrRow) -> StageFacts<'_> {
    StageFacts {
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
    }
}

#[must_use]
pub fn stage_of(pr: &PrRow) -> Stage {
    ob_prlist::stage_of(facts(pr))
}

#[must_use]
pub fn actions_of(pr: &PrRow) -> Vec<PrAction> {
    ob_prlist::actions_of(facts(pr), PrRow::flag(pr.auto_merge))
}
