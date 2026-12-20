//! What the poll judges of the cards (`Judge` of `gather`; the reaper, `createFinisher` and the state cards of `src/sidebar.ts`).

use std::collections::BTreeMap;

use ob_proto::gui::StateCard;
use ob_sidebar::{
    Entry, Finish, FinishFacts, Finisher, HostError, Judge, Progress, Reaped, progress_of_card,
};

/// Reads the server's cards, by workspace.
type Cards<'a> = dyn FnMut() -> Result<BTreeMap<String, StateCard>, HostError> + 'a;
/// Reads what decides whether a stopped workspace finished; none when git cannot read it.
type Facts<'a> = dyn Fn(&str) -> Option<FinishFacts> + 'a;
/// Records a workspace's stage when it moved.
type Noted<'a> = dyn FnMut(&str, &Progress) + 'a;

/// What the judge reads.
pub struct Reads<'a> {
    /// What obd's reaper found at its last keep tick; the sidebar only shows it.
    pub reaped: Box<dyn Fn() -> Reaped + 'a>,
    pub cards: Box<Cards<'a>>,
    pub facts: Box<Facts<'a>>,
    /// Epoch milliseconds.
    pub now_ms: Box<dyn Fn() -> f64 + 'a>,
    pub noted: Box<Noted<'a>>,
    /// Whether a tab is the Orchestrator's: the orchestration tab with an agent and no pane.
    pub orchestrator: Box<dyn Fn(&str) -> bool + 'a>,
}

impl std::fmt::Debug for Reads<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Reads").finish_non_exhaustive()
    }
}

/// The poll's judgement of one root: the reaper's marks, the finisher, the server's cards and the progress bars.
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
