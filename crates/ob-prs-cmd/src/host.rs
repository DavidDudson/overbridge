//! The pane holds no file, child or clock.

use std::collections::{HashMap, HashSet};

use ob_bindings::{BindingTarget, KeyBinding, Outcome};
use ob_decor::ListDecor;

use crate::checklist::{Held, ReviewEvent};
use crate::keys::Table;
use crate::row::PrRow;
use crate::stage::PrAction;
use crate::ui::{Watch, WsCell};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cache {
    /// When the list was written, in ms; 0 for none.
    pub at: i64,
    pub rows: Vec<PrRow>,
    pub error: Option<String>,
}

/// Shown after `error: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// URLs of the silenced PRs.
    pub silenced: HashSet<String>,
    /// None while the watch is off.
    pub watch: Option<Watch>,
    pub workspaces: HashMap<String, WsCell>,
}

pub trait Source {
    fn read(&mut self, table: Table) -> Cache;
    fn now_ms(&self) -> i64;
    fn facts(&mut self, rows: &[PrRow]) -> Facts;
}

pub trait Refresher {
    /// `force` skips the server's window.
    fn begin_refresh(&mut self, table: Table, force: bool);
    /// Ok is the note to show when the refresh said nothing else.
    fn poll_refresh(&mut self, table: Table) -> Option<Result<String, Failure>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    Act(PrAction, Box<PrRow>),
    /// `overbridge watch <verb> <ref>`.
    Watch(Vec<String>),
}

pub trait Actions {
    fn begin(&mut self, job: &Job);
    fn poll(&mut self) -> Option<Outcome>;
    fn open(&mut self, url: &str);
    /// Silences or unsilences the rows together; returns the message to show.
    fn silence(&mut self, rows: &[PrRow]) -> String;
}

pub trait Reviews {
    /// # Errors
    ///
    /// The state could not be read.
    fn review_ws(&mut self, row: &PrRow) -> Result<Option<String>, Failure>;
    /// Returns what the diff run said.
    fn diff(&mut self, ws: &str) -> String;
    fn dismiss(&mut self, ws: &str) -> String;
}

pub trait Feedback {
    fn read_held(&mut self, ws: &str) -> Option<Held>;
    /// False when the file was not written.
    fn write_held(&mut self, ws: &str, held: &Held) -> bool;
    fn post(
        &mut self,
        ws: &str,
        event: ReviewEvent,
        with_comments: bool,
        confirmed: &Held,
    ) -> String;
}

pub trait Bound {
    /// `reload` re-reads the config only when its file changed.
    fn bindings(&mut self, reload: bool) -> (Vec<KeyBinding>, Option<String>);
    fn target(&mut self, table: Table, row: &PrRow) -> BindingTarget;
    /// `input` is the prompt's text.
    fn begin_binding(&mut self, binding: &KeyBinding, target: &BindingTarget, input: Option<&str>);
    fn poll_binding(&mut self) -> Option<Outcome>;
}

/// `failed` is the first failed decorator's line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Decorated {
    pub decor: ListDecor,
    pub error: Option<String>,
}

pub trait Decorate {
    /// None when no decorator names the tab.
    fn decorate(&mut self, prs: &[PrRow], reviews: &[PrRow]) -> Option<Decorated>;
    /// Drops what the decorators remembered, after a review changed.
    fn forget(&mut self);
}

pub trait Host: Source + Refresher + Actions + Reviews + Feedback + Bound + Decorate {}

impl<All: Source + Refresher + Actions + Reviews + Feedback + Bound + Decorate> Host for All {}
