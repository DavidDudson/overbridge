//! The cards of one root: orchestration tabs and workspaces.

use std::cell::RefCell;

use ob_sidebar::{
    CardFacts, Entry, EntrySource, HostError, OrchestrationTab, QueueView, Section, TabBadge,
    orchestration_card, workspace_entry, workspace_fault,
};
use serde_json::Value;

use crate::agent_cards::AgentCards;
use crate::card_facts::CardFactsReader;

type Badges<'a> = dyn Fn(&str, Option<&QueueView>) -> Option<TabBadge> + 'a;

pub struct RootCards<'a> {
    agent: AgentCards<'a>,
    facts: CardFactsReader<'a>,
    badge: Box<Badges<'a>>,
    state: RefCell<Value>,
    queue: RefCell<Option<QueueView>>,
}

impl std::fmt::Debug for RootCards<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("RootCards").finish_non_exhaustive()
    }
}

impl<'a> RootCards<'a> {
    #[must_use]
    pub fn new(agent: AgentCards<'a>, facts: CardFactsReader<'a>, badge: Box<Badges<'a>>) -> Self {
        Self {
            agent,
            facts,
            badge,
            state: RefCell::new(Value::Null),
            queue: RefCell::new(None),
        }
    }
}

impl EntrySource for RootCards<'_> {
    fn begin(&self, state: &Value, queue: Option<&QueueView>) {
        *self.state.borrow_mut() = state.clone();
        *self.queue.borrow_mut() = queue.cloned();
    }

    fn orchestration(&self, tab: &OrchestrationTab) -> Result<Entry, HostError> {
        let badge = (self.badge)(&tab.tab, self.queue.borrow().as_ref());
        let entry = self
            .agent
            .card(&tab.tab, Section::Orchestration, &tab.label, badge.as_ref());
        let receipt = (!tab.pane).then(|| self.agent.receipt(&tab.tab)).flatten();

        Ok(orchestration_card(tab, entry, receipt))
    }

    fn workspace(&self, ws: &str, section: Section) -> Result<Entry, HostError> {
        let state = self.state.borrow();
        let record = state.get("workspaces").and_then(|all| all.get(ws));
        let fault = workspace_fault(record);
        let facts = match (&fault, record) {
            (None, Some(found)) => self.facts.facts(ws, found),
            (Some(_), _) | (None, None) => CardFacts::default(),
        };

        workspace_entry(ws, section, fault.as_deref(), &facts, &self.agent)
    }
}
