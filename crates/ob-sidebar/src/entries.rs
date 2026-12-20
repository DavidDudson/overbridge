//! The sidebar's card list (`entries`, `orchestrationEntry` and `withReceipt` of `src/sidebar.ts`).

use ob_proto::agent::AgentState;
use serde_json::Value;

use crate::assemble::guarded_entry;
use crate::entry::{Entry, Section};
use crate::links::{QueueView, checks_of};
use crate::look::Receipt;
use crate::reap::HostError;

/// An orchestration tab: it always stays open, ahead of the workspaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestrationTab {
    pub tab: String,
    pub label: String,
    /// It runs a pane of its own, so its card never carries an agent's last turn.
    pub pane: bool,
}

/// Where the list's cards come from. Each call may fail for one card without costing the others.
pub trait EntrySource {
    /// Told the state and the check queue a list is about to be built from, before any card is asked for.
    fn begin(&self, _state: &Value, _queue: Option<&QueueView>) {}
    /// The card of an orchestration tab.
    ///
    /// # Errors
    /// When a file the card reads cannot be read.
    fn orchestration(&self, tab: &OrchestrationTab) -> Result<Entry, HostError>;
    /// The card of a workspace in `section`.
    ///
    /// # Errors
    /// When the workspace's record or files cannot be read.
    fn workspace(&self, ws: &str, section: Section) -> Result<Entry, HostError>;
}

/// The orchestration tabs, then every workspace in `ordered`, each built on its own: one whose readers fail gets a fault card.
#[must_use]
pub fn entries(
    tabs: &[OrchestrationTab],
    ordered: &[(String, Section)],
    queue: Option<&QueueView>,
    source: &impl EntrySource,
) -> Vec<Entry> {
    let pinned = tabs.iter().map(|tab| {
        guarded_entry(
            &tab.tab,
            Section::Orchestration,
            Some(&tab.label),
            source.orchestration(tab),
        )
    });
    let workspaces = ordered.iter().map(|(ws, section)| {
        let card = guarded_entry(ws, *section, None, source.workspace(ws, *section));

        Entry {
            checks: checks_of(queue, ws).or(card.checks),
            ..card
        }
    });

    pinned.chain(workspaces).collect()
}

/// An orchestration tab's card: its own, or for a tab with no pane of its own (the Orchestrator) the agent's last turn while it is not working.
#[must_use]
pub fn orchestration_card(tab: &OrchestrationTab, entry: Entry, receipt: Option<Receipt>) -> Entry {
    if tab.pane || entry.state == Some(AgentState::Busy) {
        return entry;
    }

    Entry {
        receipt: receipt.or(entry.receipt),
        ..entry
    }
}

/// `list` with the last-turn receipt on `selected`'s card, the one the pane shows; a working or unreadable card has none.
#[must_use]
pub fn with_receipt(
    list: Vec<Entry>,
    selected: &str,
    read: impl Fn(&str) -> Option<Receipt>,
) -> Vec<Entry> {
    list.into_iter()
        .map(|card| {
            let wanted = card.tab == selected
                && card.fault.as_deref().is_none_or(str::is_empty)
                && card.state != Some(AgentState::Busy);

            match wanted.then(|| read(&card.tab)).flatten() {
                Some(receipt) => Entry {
                    receipt: Some(receipt),
                    ..card
                },
                None => card,
            }
        })
        .collect()
}
