//! What the top pane reads of the world and what a press can ask the machine to do. The pane holds no file, child or
//! clock of its own, so its tests need none.

use crate::buttons::Pane;
use crate::model::{App, PrTarget, Snapshot};

/// Why a read or a run failed, as the pane shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

/// What the timer should do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    Idle,
    /// Read the cache again.
    Reload,
    /// Rebuild the cache, then read it.
    Refresh,
}

/// A run a press started, which the pane keeps drawing beside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Start the app at this index of the snapshot.
    Start(usize),
    Stop(usize),
    /// Run the configured button at this index of the snapshot.
    Run(usize),
    Pane(Pane),
    /// Turn the PR (or its stack) ready for review (`ready`), or back to draft.
    Ready {
        pr: PrTarget,
        ready: bool,
    },
    Merge(PrTarget),
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub job: Job,
    pub ok: bool,
    pub message: String,
}

/// What the pane reads.
pub trait Source {
    /// The snapshot, read again.
    fn read(&mut self) -> Snapshot;
    /// The clock, in ms.
    fn now_ms(&self) -> u64;
    /// What the timer should do, given when the pane last read and last refreshed: a hidden tab reads rarely and never refreshes.
    fn due(&mut self, last_reload: u64, last_refresh: u64) -> Due;
    /// Keys pressed from outside the pane (the leader chord), oldest first.
    fn presses(&mut self) -> Vec<String>;
    /// The app's log path and its last line, for the message row.
    fn last_log(&mut self, app: &App) -> String;
}

/// The rebuild of the cache, which runs beside the pane.
pub trait Refresher {
    /// Start a rebuild in the background; `force` also reruns the buttons' `status` commands.
    fn begin_refresh(&mut self, force: bool);
    /// The finished rebuild's outcome, once it has one.
    fn poll_refresh(&mut self) -> Option<Result<(), Failure>>;
}

/// What a press can ask the machine to do.
pub trait Actions {
    /// Start a run in the background.
    ///
    /// # Errors
    ///
    /// Why it could not start, as the message row shows it.
    fn begin(&mut self, job: &Job, snap: &Snapshot) -> Result<(), Failure>;
    /// The outcome of a run `begin` started, once it has one.
    fn poll(&mut self) -> Option<Done>;
    /// Open a link in the browser.
    fn open(&mut self, url: &str);
    /// Launch a command detached; false when it is not installed.
    fn spawn(&mut self, cmd: &[String]) -> bool;
    /// Begin removing the workspace: a message when it said something.
    fn remove(&mut self) -> Option<String>;
}

/// The pane's height in the multiplexer.
pub trait Rows {
    /// Tell the multiplexer the panel needs `rows` rows; whether it took.
    fn fit_rows(&mut self, rows: usize) -> bool;
}

/// Everything the pane needs from the world.
pub trait Host: Source + Refresher + Actions + Rows {}

impl<All: Source + Refresher + Actions + Rows> Host for All {}
