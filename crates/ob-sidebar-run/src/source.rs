//! What the poll reads of the state file, the multiplexer and the cards (`Source` of `gather`; `readState`, `entries` and `recentlyFinished` of `src/sidebar.ts`).

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::PathBuf;

use ob_mux::tmux::Mux;
use ob_sidebar::{
    Entry, EntrySource, FileText, Finished, HostError, OrchestrationTab, QueueView, Record, Source,
    StateRead, entries, recently_finished, try_read_state, workspace_order,
};
use serde_json::Value;

/// Reads the check queue.
type Queue<'a> = dyn FnMut() -> Result<Option<QueueView>, HostError> + 'a;
/// What the state says of each workspace.
type Records<'a> = dyn Fn(&Value) -> Vec<Record> + 'a;
/// The workspaces the watch follows.
type Watched<'a> = dyn Fn(&Value) -> HashSet<String> + 'a;

/// What the poll's source reads beyond the state file and the multiplexer.
pub struct Reach<'a> {
    pub queue: Box<Queue<'a>>,
    pub records: Box<Records<'a>>,
    pub watched: Box<Watched<'a>>,
}

impl std::fmt::Debug for Reach<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Reach").finish_non_exhaustive()
    }
}

/// The poll's reads of one root: the state file, the multiplexer's tabs and the cards each tab gets.
pub struct StateSource<'a, E: EntrySource> {
    file: PathBuf,
    mux: &'a dyn Mux,
    tabs: Vec<OrchestrationTab>,
    cards: E,
    reach: Reach<'a>,
}

impl<E: EntrySource> std::fmt::Debug for StateSource<'_, E> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("StateSource")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl<'a, E: EntrySource> StateSource<'a, E> {
    /// A source over the state file `file`; `tabs` are the orchestration tabs, which always stay open.
    #[must_use]
    pub const fn new(
        file: PathBuf,
        mux: &'a dyn Mux,
        tabs: Vec<OrchestrationTab>,
        cards: E,
        reach: Reach<'a>,
    ) -> Self {
        Self {
            file,
            mux,
            tabs,
            cards,
            reach,
        }
    }
}

fn text_of(file: &PathBuf) -> FileText {
    match std::fs::read_to_string(file) {
        Ok(text) => FileText::Text(text),
        Err(why) if why.kind() == ErrorKind::NotFound => FileText::Missing,
        Err(why) => FileText::Unreadable(why.to_string()),
    }
}

impl<E: EntrySource> Source for StateSource<'_, E> {
    type State = Value;
    type Queue = QueueView;

    fn read_state(&mut self, _last: &Value) -> Result<StateRead<Value>, HostError> {
        let doc = try_read_state(&text_of(&self.file));

        Ok(StateRead {
            state: doc.state,
            fault: doc.fault,
        })
    }

    fn tab_order(&mut self) -> Result<Vec<String>, HostError> {
        Ok(self.mux.view().0)
    }

    fn queue(&mut self) -> Result<Option<QueueView>, HostError> {
        (self.reach.queue)()
    }

    fn entries(
        &mut self,
        order: &[String],
        state: &Value,
        queue: Option<&QueueView>,
    ) -> Result<Vec<Entry>, HostError> {
        let ordered = workspace_order(
            order,
            &(self.reach.records)(state),
            &(self.reach.watched)(state),
        );

        self.cards.begin(state, queue);

        Ok(entries(&self.tabs, &ordered, queue, &self.cards))
    }

    fn finished_log(&mut self, state: &Value) -> Result<Vec<Finished>, HostError> {
        let log: Vec<Finished> = state
            .get("cleanups")
            .and_then(Value::as_array)
            .map_or_default(|rows| {
                rows.iter()
                    .filter_map(|row| serde_json::from_value(row.clone()).ok())
                    .collect()
            });
        let live: HashSet<String> = state
            .get("workspaces")
            .and_then(Value::as_object)
            .map_or_default(|all| all.keys().cloned().collect());

        Ok(recently_finished(&log, &live))
    }
}
