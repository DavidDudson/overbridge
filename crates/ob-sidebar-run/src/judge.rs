//! What the poll judges of the cards.

use std::collections::BTreeMap;

use ob_proto::gui::StateCard;
use ob_sidebar::{
    Entry, Finish, FinishFacts, Finisher, HostError, Judge, Progress, Reaped, progress_of_card,
};

/// Server cards by workspace.
type Cards<'a> = dyn FnMut() -> Result<BTreeMap<String, StateCard>, HostError> + 'a;
/// None when git cannot read them.
type Facts<'a> = dyn Fn(&str) -> Option<FinishFacts> + 'a;
/// Records a moved stage.
type Noted<'a> = dyn FnMut(&str, &Progress) + 'a;

pub struct Reads<'a> {
    /// From obd's reaper at its last keep tick; display only.
    pub reaped: Box<dyn Fn() -> Reaped + 'a>,
    pub cards: Box<Cards<'a>>,
    pub facts: Box<Facts<'a>>,
    /// Epoch milliseconds.
    pub now_ms: Box<dyn Fn() -> f64 + 'a>,
    pub noted: Box<Noted<'a>>,
    /// The Orchestrator's tab: the orchestration tab with an agent and no pane.
    pub orchestrator: Box<dyn Fn(&str) -> bool + 'a>,
}

impl std::fmt::Debug for Reads<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Reads").finish_non_exhaustive()
    }
}

pub struct RootJudge<'a> {
    finisher: Finisher,
    reads: Reads<'a>,
}

impl std::fmt::Debug for RootJudge<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("RootJudge").finish_non_exhaustive()
    }
}

impl<'a> RootJudge<'a> {
    #[must_use]
    pub fn new(reads: Reads<'a>) -> Self {
        Self {
            finisher: Finisher::default(),
            reads,
        }
    }
}

impl Judge for RootJudge<'_> {
    fn reap(&mut self, _list: &[Entry]) -> Result<Reaped, HostError> {
        Ok((self.reads.reaped)())
    }

    fn finish(&mut self, stopped: &[String]) -> Result<BTreeMap<String, Finish>, HostError> {
        let now = (self.reads.now_ms)();
        let facts = &self.reads.facts;

        Ok(self.finisher.judge(stopped, now, |ws| facts(ws)))
    }

    fn cards(&mut self) -> Result<BTreeMap<String, StateCard>, HostError> {
        (self.reads.cards)()
    }

    fn progress(&mut self, tab: &str, card: &StateCard) -> Option<Progress> {
        let found = progress_of_card(card)?;

        (self.reads.noted)(tab, &found);

        Some(found)
    }

    fn is_orchestrator(&self, tab: &str) -> bool {
        (self.reads.orchestrator)(tab)
    }
}
