//! What the Pull Requests pane reads of the world and what a key can ask the machine to do. The pane holds no file, child or
//! clock of its own, so the tests need none.

use std::collections::{HashMap, HashSet};

use ob_bindings::{BindingTarget, KeyBinding, Outcome};
use ob_decor::ListDecor;

use crate::checklist::{Held, ReviewEvent};
use crate::keys::Table;
use crate::row::PrRow;
use crate::stage::PrAction;
use crate::ui::{Watch, WsCell};

/// A list as the pane reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cache {
    /// When the list was written, in ms; 0 for none.
    pub at: i64,
    pub rows: Vec<PrRow>,
    /// Why the last read of the list failed.
    pub error: Option<String>,
}

/// Why a read or a run failed, as the pane shows it after `error: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

/// The facts of the machine the rows are drawn with.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// URLs of the silenced PRs.
    pub silenced: HashSet<String>,
    /// The watch's marks, none while the watch is off.
    pub watch: Option<Watch>,
    pub workspaces: HashMap<String, WsCell>,
}

/// What the pane reads.
pub trait Source {
    /// Read a list's cache again.
    fn read(&mut self, table: Table) -> Cache;
    /// The clock, in ms.
    fn now_ms(&self) -> i64;
    /// The silence, watch and workspace facts of `rows`, read again.
    fn facts(&mut self, rows: &[PrRow]) -> Facts;
}

/// The refresh of a list, which runs beside the pane.
pub trait Refresher {
    /// Start a refresh in the background; `force` skips the server's window.
    fn begin_refresh(&mut self, table: Table, force: bool);
    /// The finished refresh's outcome, once it has one: the note to show when it said nothing else, or why it failed.
    fn poll_refresh(&mut self, table: Table) -> Option<Result<String, Failure>>;
}

/// A run the PRs table keeps drawing beside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    Act(PrAction, Box<PrRow>),
    /// `overbridge watch <verb> <ref>`.
    Watch(Vec<String>),
}

/// What a key can ask the machine to do.
pub trait Actions {
    /// Start a PR action or a watch command in the background.
    fn begin(&mut self, job: &Job);
    /// The outcome of the run `begin` started, once it has one.
    fn poll(&mut self) -> Option<Outcome>;
    /// Open a link in the browser.
    fn open(&mut self, url: &str);
    /// Silence or unsilence the PRs a row stands for together: the message to show.
    fn silence(&mut self, rows: &[PrRow]) -> String;
}

/// The review environment of a review request.
pub trait Reviews {
    /// The review environment of `row`.
    ///
    /// # Errors
    ///
    /// Why the state could not be read.
    fn review_ws(&mut self, row: &PrRow) -> Result<Option<String>, Failure>;
    /// Open the diff of the environment: what it said.
    fn diff(&mut self, ws: &str) -> String;
    /// Dismiss the environment: what it said.
    fn dismiss(&mut self, ws: &str) -> String;
}

/// The feedback the review agent held back for the user, and its posting.
pub trait Feedback {
    /// The held feedback of the environment.
    fn read_held(&mut self, ws: &str) -> Option<Held>;
    /// Save the toggled checklist: whether it reached the file.
    fn write_held(&mut self, ws: &str, held: &Held) -> bool;
    /// Post the confirmed feedback: what it said.
    fn post(
        &mut self,
        ws: &str,
        event: ReviewEvent,
        with_comments: bool,
        confirmed: &Held,
    ) -> String;
}

/// The root config's bindings and the runs they start.
pub trait Bound {
    /// The pane's bindings and why they did not load; `reload` re-reads the config when its file changed.
    fn bindings(&mut self, reload: bool) -> (Vec<KeyBinding>, Option<String>);
    /// What a binding acts on for `row` of `table`.
    fn target(&mut self, table: Table, row: &PrRow) -> BindingTarget;
    /// Carry out `binding`. `input` is the prompt's text.
    fn begin_binding(&mut self, binding: &KeyBinding, target: &BindingTarget, input: Option<&str>);
    /// The outcome of the run `begin_binding` started, once it has one.
    fn poll_binding(&mut self) -> Option<Outcome>;
}

/// What the decorators of the tab said, and the first failed decorator's line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Decorated {
    pub decor: ListDecor,
    pub error: Option<String>,
}

/// The decorators of the tab.
pub trait Decorate {
    /// One decorate turn over both tables' rows; none when no decorator names the tab.
    fn decorate(&mut self, prs: &[PrRow], reviews: &[PrRow]) -> Option<Decorated>;
    /// Drop what the decorators remembered, after a review changed.
    fn forget(&mut self);
}

/// Everything the pane needs from the world.
pub trait Host: Source + Refresher + Actions + Reviews + Feedback + Bound + Decorate {}

impl<All: Source + Refresher + Actions + Reviews + Feedback + Bound + Decorate> Host for All {}
