//! What the poll judges of the cards (`Judge` of `gather`; the reaper, `createFinisher` and the state cards of `src/sidebar.ts`).

use std::collections::BTreeMap;

use ob_proto::gui::StateCard;
use ob_sidebar::{Entry, Finish, FinishFacts, Finisher, HostError, Judge, Progress, ReapCandidate, ReapHost, Reaped, Reaper, Section, progress_of_card};

/// Reads the server's cards, by workspace.
type Cards<'a> = dyn FnMut() -> Result<BTreeMap<String, StateCard>, HostError> + 'a;
/// Reads what decides whether a stopped workspace finished; none when git cannot read it.
type Facts<'a> = dyn Fn(&str) -> Option<FinishFacts> + 'a;
/// Records a workspace's stage when it moved.
type Noted<'a> = dyn FnMut(&str, &Progress) + 'a;

/// What the judge reads and runs beyond the reaper's host.
pub struct Reads<'a> {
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

/// The poll's judgement of one root: the reaper, the finisher, the server's cards and the progress bars.
pub struct RootJudge<'a, H: ReapHost> {
    host: H,
    reaper: Reaper,
    finisher: Finisher,
    reads: Reads<'a>,
}

impl<H: ReapHost> std::fmt::Debug for RootJudge<'_, H> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("RootJudge").finish_non_exhaustive()
    }
}

impl<'a, H: ReapHost> RootJudge<'a, H> {
    #[must_use]
    pub fn new(host: H, reads: Reads<'a>) -> Self {
        Self { host, reaper: Reaper::default(), finisher: Finisher::default(), reads }
    }
}

fn candidate(entry: &Entry) -> ReapCandidate {
    ReapCandidate { tab: entry.tab.clone(), error: entry.error.clone(), fault: entry.fault.clone(), admin: entry.admin, orchestration: entry.section == Section::Orchestration }
}

impl<H: ReapHost> Judge for RootJudge<'_, H> {
    fn reap(&mut self, list: &[Entry]) -> Result<Reaped, HostError> {
        let candidates: Vec<ReapCandidate> = list.iter().map(candidate).collect();

        Ok(self.reaper.reap(&self.host, &candidates, (self.reads.now_ms)()))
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
