//! The pane holds no file, child or clock of its own, so its tests need none.

use crate::buttons::Pane;
use crate::model::{App, PrTarget, Snapshot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    Idle,
    Reload,
    Refresh,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    Start(usize),
    Stop(usize),
    Run(usize),
    Pane(Pane),
    /// `ready` false turns the PR (or stack) back to draft.
    Ready {
        pr: PrTarget,
        ready: bool,
    },
    Merge(PrTarget),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub job: Job,
    pub ok: bool,
    pub message: String,
}

pub trait Source {
    fn read(&mut self) -> Snapshot;
    fn now_ms(&self) -> u64;
    /// A hidden tab reads rarely and never refreshes.
    fn due(&mut self, last_reload: u64, last_refresh: u64) -> Due;
    /// From outside the pane (the leader chord), oldest first.
    fn presses(&mut self) -> Vec<String>;
    fn last_log(&mut self, app: &App) -> String;
}

pub trait Refresher {
    /// `force` also reruns the buttons' `status` commands.
    fn begin_refresh(&mut self, force: bool);
    fn poll_refresh(&mut self) -> Option<Result<(), Failure>>;
}

pub trait Actions {
    /// # Errors
    ///
    /// Why it could not start.
    fn begin(&mut self, job: &Job, snap: &Snapshot) -> Result<(), Failure>;
    fn poll(&mut self) -> Option<Done>;
    fn open(&mut self, url: &str);
    /// False when it is not installed.
    fn spawn(&mut self, cmd: &[String]) -> bool;
    fn remove(&mut self) -> Option<String>;
}

pub trait Rows {
    /// False when the multiplexer did not take it.
    fn fit_rows(&mut self, rows: usize) -> bool;
}

pub trait Host: Source + Refresher + Actions + Rows {}

impl<All: Source + Refresher + Actions + Rows> Host for All {}
