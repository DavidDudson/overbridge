//! One poll (`gather` of `src/sidebar.ts`): each reader runs on its own, the first failure becomes the poll's fault, and its part keeps
//! the last poll's value or an empty one.

use std::collections::BTreeMap;

use ob_proto::gui::StateCard;
use serde_json::Value;

use crate::entry::{Entry, Finish, Progress};
use crate::finished::Finished;
use crate::limits::Limits;
use crate::poll::{Facts, settle, stopped_tabs, with_counts};
use crate::reap::{HostError, Reaped};

type Read<T> = Result<T, HostError>;

/// The state file as read: what parsed, and why a bad file did not.
#[derive(Debug, Clone)]
pub struct StateRead<S> {
    pub state: S,
    pub fault: Option<String>,
}

/// The cards with their decor, and a failed decorator's one-line error for the footer.
#[derive(Debug, Clone)]
pub struct Decorated {
    pub list: Vec<Entry>,
    pub error: Option<String>,
}

/// One poll's result. The last good one is kept, so a poll that fails keeps the list on screen.
#[derive(Debug, Clone)]
pub struct Model<S> {
    pub list: Vec<Entry>,
    pub limits: Option<Limits>,
    pub working_hours: Option<Value>,
    /// The last state that parsed.
    pub state: S,
    pub finished: Vec<Finished>,
    /// The first thing that failed this poll.
    pub fault: Option<String>,
    /// Every thing that failed this poll, for the error log.
    pub faults: Vec<String>,
    pub error_hint: Option<String>,
    pub decor_error: Option<String>,
}

/// What the poll reads of the files and the server.
pub trait Source {
    type State: Clone;
    type Queue;

    /// # Errors
    /// When the state file cannot be read at all.
    fn read_state(&mut self, last: &Self::State) -> Read<StateRead<Self::State>>;
    /// # Errors
    /// When the multiplexer cannot list its tabs.
    fn tab_order(&mut self) -> Read<Vec<String>>;
    /// # Errors
    /// When the check queue cannot be read.
    fn queue(&mut self) -> Read<Option<Self::Queue>>;
    /// # Errors
    /// When the list cannot be built.
    fn entries(&mut self, order: &[String], state: &Self::State, queue: Option<&Self::Queue>) -> Read<Vec<Entry>>;
    /// The auto-remove records of the state, which the finished rows come from.
    ///
    /// # Errors
    /// When the records cannot be read.
    fn finished_log(&mut self, state: &Self::State) -> Read<Vec<Finished>>;
}

/// What the poll keeps running: the tabs, the sweep and the watch.
pub trait Upkeep<S> {
    /// # Errors
    /// When a closed orchestration tab cannot be reopened.
    fn keep_orchestration(&mut self, order: &[String]) -> Read<()>;
    /// # Errors
    /// When this tab's Claude pane cannot be reopened.
    fn keep_agent(&mut self, state: &S) -> Read<()>;
    /// # Errors
    /// When the merged-PR sweep cannot start.
    fn sweep(&mut self) -> Read<()>;
    /// # Errors
    /// When the watch tick cannot start.
    fn watch(&mut self, state: &S) -> Read<()>;
}

/// What the poll judges of the cards.
pub trait Judge {
    /// # Errors
    /// When the reaper cannot run.
    fn reap(&mut self, list: &[Entry]) -> Read<Reaped>;
    /// # Errors
    /// When the verdicts cannot be read.
    fn finish(&mut self, stopped: &[String]) -> Read<BTreeMap<String, Finish>>;
    /// # Errors
    /// When the server's cards cannot be read.
    fn cards(&mut self) -> Read<BTreeMap<String, StateCard>>;
    /// The bar of a card, noting the stage it is at.
    fn progress(&mut self, tab: &str, card: &StateCard) -> Option<Progress>;
    /// Whether a tab is the Orchestrator's: the orchestration tab with an agent and no pane.
    fn is_orchestrator(&self, tab: &str) -> bool;
}

/// What the poll adds around the list.
pub trait Extras<S> {
    /// # Errors
    /// When a decorator cannot be read.
    fn decorate(&mut self, list: &[Entry], state: &S) -> Read<Option<Decorated>>;
    /// # Errors
    /// When the limits file cannot be read.
    fn limits(&mut self) -> Read<Option<Limits>>;
    /// # Errors
    /// When the working hours cannot be read.
    fn working_hours(&mut self) -> Read<Option<Value>>;
    /// # Errors
    /// When the error log cannot be read.
    fn errors(&mut self) -> Read<Option<String>>;
}

/// The readers of one poll.
#[derive(Debug)]
pub struct Readers<'a, So, Up, Ju, Ex> {
    pub source: &'a mut So,
    pub upkeep: &'a mut Up,
    pub judge: &'a mut Ju,
    pub extras: &'a mut Ex,
}

/// The failures of one poll, in the order they happened.
#[derive(Default)]
struct Attempts {
    faults: Vec<String>,
}

impl Attempts {
    fn attempt<T>(&mut self, what: &str, result: Read<T>, fallback: impl FnOnce() -> T) -> T {
        result.unwrap_or_else(|HostError(why)| {
            self.faults.push(format!("{what}: {why}"));
            fallback()
        })
    }
}

fn settled(raw: &Entry, cards: &BTreeMap<String, StateCard>, finished: &BTreeMap<String, Finish>, reaped: &Reaped, judge: &mut impl Judge) -> Entry {
    let card = cards.get(&raw.tab);
    let progress = card
        .filter(|_| raw.fault.is_none())
        .and_then(|found| judge.progress(&raw.tab, found));

    settle(
        raw,
        &Facts {
            card,
            progress: progress.as_ref(),
            finish: finished.get(&raw.tab).copied(),
            fault: reaped.faults.get(&raw.tab).map(String::as_str),
            unsaved: reaped.unsaved.contains(&raw.tab),
        },
    )
}

/// One poll. State is read first, so a bad state file is reported as itself; the upkeep that would only hit it again waits for the
/// file to be readable.
pub fn gather<So, Up, Ju, Ex>(readers: &mut Readers<'_, So, Up, Ju, Ex>, last: &Model<So::State>) -> Model<So::State>
where
    So: Source,
    Up: Upkeep<So::State>,
    Ju: Judge,
    Ex: Extras<So::State>,
{
    let mut attempts = Attempts::default();
    let fallback = StateRead { state: last.state.clone(), fault: None };
    let file = attempts.attempt("state", readers.source.read_state(&last.state), || fallback);

    attempts.faults.extend(file.fault);

    let readable = attempts.faults.is_empty();
    let state = if readable { file.state } else { last.state.clone() };
    let order = attempts.attempt("tabs", readers.source.tab_order(), Vec::new);

    attempts.attempt("orchestration tabs", readers.upkeep.keep_orchestration(&order), || ());

    if readable {
        attempts.attempt("agent pane", readers.upkeep.keep_agent(&state), || ());
        attempts.attempt("merge sweep", readers.upkeep.sweep(), || ());
        attempts.attempt("watch", readers.upkeep.watch(&state), || ());
    }

    let queue = attempts.attempt("check queue", readers.source.queue(), || None);
    let entries = readers.source.entries(&order, &state, queue.as_ref());
    let found = attempts.attempt("workspace list", entries, || last.list.clone());
    let removal = attempts.attempt("auto-remove", readers.judge.reap(&found), Reaped::default);
    let verdicts = attempts.attempt("finish", readers.judge.finish(&stopped_tabs(&found)), BTreeMap::new);
    let cards = attempts.attempt("state cards", readers.judge.cards(), BTreeMap::new);
    let judged: Vec<Entry> = found
        .iter()
        .map(|raw| settled(raw, &cards, &verdicts, &removal, readers.judge))
        .collect();
    let decorated = attempts.attempt("decorators", readers.extras.decorate(&judged, &state), || None);
    let limits = attempts.attempt("limits", readers.extras.limits(), || None);
    let working_hours = attempts.attempt("working hours", readers.extras.working_hours(), || None);
    let log = readers.source.finished_log(&state);
    let finished = attempts.attempt("recently finished", log, || last.finished.clone());
    let decor_error = decorated.as_ref().and_then(|decor| decor.error.clone());
    let shown = decorated.map_or(judged, |decor| decor.list);
    let error_hint = attempts.attempt("errors", readers.extras.errors(), || None);

    Model {
        list: with_counts(&shown, |tab| readers.judge.is_orchestrator(tab)),
        limits,
        working_hours,
        state,
        finished,
        fault: attempts.faults.first().cloned(),
        faults: attempts.faults,
        error_hint,
        decor_error,
    }
}
