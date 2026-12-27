use std::fmt;
use std::path::PathBuf;

use ob_checkq::estimate::read_estimates;
use ob_checkq::run::stop_ticket;
use ob_checkq::ticket::{
    OverridesError, Ticket, file_name, read_overrides, read_overrides_for_write, read_tickets,
    split_queue, write_overrides,
};
use ob_fs::FsError;
use ob_history::calls::{Call, recent};
use ob_history::record::Record;
use ob_history::store::{Files, Logs, workspaces};
use ob_history::views::Tool;
use ob_proto::history::HistoryRecord;
use thiserror::Error;

use crate::{
    CheckRow, ContextCall, Move, QueueEstimates, RecentCheck, check_rows, moved_overrides,
    queue_estimates,
};

const LIMIT: usize = 500;
/// The newest runs a table lists; [`Source::checks`] returns every run in the window.
pub const SHOWN_RUNS: usize = LIMIT;
const HISTORY: &str = "history";

#[derive(Debug, Clone, Default)]
pub struct QueueData {
    pub rows: Vec<CheckRow>,
    pub estimates: QueueEstimates,
    pub fault: Option<String>,
}

#[derive(Debug, Error)]
pub enum MoveError {
    #[error("A running check has already started; only waiting checks move")]
    Running,
    #[error(
        "An older overbridge has a check queued, so the queue runs in time order until it leaves"
    )]
    Unranked,
    #[error("That check already finished")]
    Gone,
    #[error("error: could not save the queue order: {0}")]
    Read(#[from] OverridesError),
    #[error("error: could not save the queue order: {0}")]
    Write(#[from] FsError),
}

#[must_use]
pub fn move_refusal(rows: &[CheckRow], selected: usize) -> Option<MoveError> {
    if rows.get(selected).is_some_and(|row| row.running) {
        return Some(MoveError::Running);
    }

    rows.iter()
        .any(|row| row.ticket.rank.is_none())
        .then_some(MoveError::Unranked)
}

pub trait Source {
    fn queue(&mut self, now_ms: i64) -> QueueData;

    #[expect(clippy::missing_errors_doc, reason = "the variants name each refusal")]
    fn move_check(&mut self, name: &str, step: Move) -> Result<(), MoveError>;

    fn kill_check(&mut self, name: &str) -> Option<Ticket>;

    fn checks(&mut self, since_ms: i64, now_ms: i64) -> Vec<RecentCheck>;

    fn calls(&mut self, tool: Tool, since_ms: i64, now_ms: i64) -> Vec<Call>;
}

pub struct Disk {
    meta: PathBuf,
    alive: Box<dyn Fn(i64) -> bool + Send>,
    logs: Option<Box<dyn Logs + Send>>,
}

impl fmt::Debug for Disk {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Disk")
            .field("meta", &self.meta)
            .finish_non_exhaustive()
    }
}

impl Disk {
    #[must_use]
    pub fn new(meta: PathBuf, alive: Box<dyn Fn(i64) -> bool + Send>) -> Self {
        Self {
            meta,
            alive,
            logs: None,
        }
    }

    /// Read history through `logs` instead of the whole files.
    #[must_use]
    pub fn reading(mut self, logs: Box<dyn Logs + Send>) -> Self {
        self.logs = Some(logs);
        self
    }

    fn queue_dir(&self) -> PathBuf {
        self.meta.join("check-queue")
    }

    fn history(&self, ws: &str, since_ms: i64) -> (String, Vec<Record>) {
        let since = ob_history::num::to_f64(since_ms);
        let bytes = self.logs.as_ref().map_or_else(
            || Files(&self.meta).lines(HISTORY, ws),
            |logs| logs.lines_since(HISTORY, ws, since_ms),
        );
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let records = text
            .lines()
            .filter_map(|line| serde_json::from_str::<Record>(line.trim_end()).ok())
            .filter(|record| record.at() >= since)
            .collect();

        (text, records)
    }
}

/// History rows one workspace at a time, so a holder re-reads only the logs that changed and no
/// read holds every workspace's records at once.
pub trait PerWorkspace {
    /// The workspaces with history, in name order.
    fn history_workspaces(&self) -> Vec<String>;

    /// Every run of `ws` since `since_ms`, in file order.
    fn checks_of(&mut self, ws: &str, since_ms: i64) -> Vec<RecentCheck>;

    /// The newest calls of `ws` since `since_ms`, newest first, as many as a table lists.
    fn calls_of(&mut self, ws: &str, tool: Tool, since_ms: i64, now_ms: i64) -> Vec<Call>;
}

/// Every workspace's runs as one list, newest first.
#[must_use]
pub fn merged_runs(per_ws: impl IntoIterator<Item = RecentCheck>) -> Vec<RecentCheck> {
    let mut runs: Vec<RecentCheck> = per_ws.into_iter().collect();
    runs.sort_by_key(|run| std::cmp::Reverse(run.record.at));

    runs
}

/// Every workspace's calls as one table, newest first.
#[must_use]
pub fn merged_calls(per_ws: impl IntoIterator<Item = Call>) -> Vec<Call> {
    let mut calls: Vec<Call> = per_ws.into_iter().collect();
    calls.sort_by(|first, second| second.start.total_cmp(&first.start));
    calls.truncate(LIMIT);

    calls
}

impl PerWorkspace for Disk {
    fn history_workspaces(&self) -> Vec<String> {
        workspaces(&self.meta.join(HISTORY))
    }

    fn checks_of(&mut self, ws: &str, since_ms: i64) -> Vec<RecentCheck> {
        let (text, records) = self.history(ws, since_ms);

        check_runs(ws, &text, records, since_ms)
    }

    fn calls_of(&mut self, ws: &str, tool: Tool, since_ms: i64, now_ms: i64) -> Vec<Call> {
        let (_text, records) = self.history(ws, since_ms);
        let mut calls = recent([(ws, &records)], tool, ob_history::num::to_f64(now_ms));
        calls.truncate(LIMIT);

        calls
    }
}

fn context_of(bash: &[Call], at: u64) -> Option<ContextCall> {
    let at = ob_history::num::to_f64(at);

    bash.iter()
        .filter(|call| call.start <= at && call.end.is_some_and(|end| at <= end))
        .max_by(|first, second| first.start.total_cmp(&second.start))
        .and_then(|call| call.ctx.as_ref())
        .map(|ctx| ContextCall {
            added: ctx
                .added
                .and_then(|added| num_traits::ToPrimitive::to_i64(&added)),
        })
}

fn check_runs(ws: &str, text: &str, records: Vec<Record>, since_ms: i64) -> Vec<RecentCheck> {
    let since = u64::try_from(since_ms).unwrap_or(0);
    let all = [(ws.to_owned(), records)];
    let bash = recent(
        all.iter().map(|(ws, records)| (ws.as_str(), records)),
        Tool::Bash,
        0.0,
    );

    text.lines()
        .filter(|line| line.contains("check"))
        .filter_map(|line| serde_json::from_str::<HistoryRecord>(line).ok())
        .filter_map(|record| {
            let HistoryRecord::Check(check) = record else {
                return None;
            };

            (check.at >= since).then(|| RecentCheck {
                ws: ws.to_owned(),
                ctx: context_of(&bash, check.at),
                record: *check,
            })
        })
        .collect()
}

impl Source for Disk {
    fn queue(&mut self, now_ms: i64) -> QueueData {
        let dir = self.queue_dir();
        let (overrides, fault) = match read_overrides_for_write(&dir) {
            Ok(overrides) => (overrides, None),
            Err(why) => (
                read_overrides(&dir),
                Some(format!("error: moves are ignored: {why}")),
            ),
        };
        // A dead owner's ticket is only hidden here: reading the queue must not remove files the queue itself reaps.
        let (live, _dead) = split_queue(read_tickets(&dir, &overrides), |pid| (self.alive)(pid));
        let (running, waiting): (Vec<Ticket>, Vec<Ticket>) =
            live.into_iter().partition(Ticket::is_running);
        let estimates = queue_estimates(
            &running,
            &waiting,
            &read_estimates(&self.meta),
            now_ms,
            None,
        );

        QueueData {
            rows: check_rows(&running, &waiting, &overrides, &estimates),
            estimates,
            fault,
        }
    }

    fn move_check(&mut self, name: &str, step: Move) -> Result<(), MoveError> {
        let dir = self.queue_dir();
        let rows = self.queue(0).rows;
        let selected = rows
            .iter()
            .position(|row| file_name(&row.ticket) == name)
            .ok_or(MoveError::Gone)?;

        if let Some(refusal) = move_refusal(&rows, selected) {
            return Err(refusal);
        }
        let overrides = read_overrides_for_write(&dir)?;

        if let Some(next) = moved_overrides(&rows, selected, step, &overrides) {
            write_overrides(&dir, &next)?;
        }

        Ok(())
    }

    fn kill_check(&mut self, name: &str) -> Option<Ticket> {
        let row = self
            .queue(0)
            .rows
            .into_iter()
            .find(|row| file_name(&row.ticket) == name)?;

        stop_ticket(&row.ticket, &self.queue_dir());

        Some(row.ticket)
    }

    fn checks(&mut self, since_ms: i64, _now_ms: i64) -> Vec<RecentCheck> {
        let names = self.history_workspaces();

        merged_runs(names.iter().flat_map(|ws| self.checks_of(ws, since_ms)))
    }

    fn calls(&mut self, tool: Tool, since_ms: i64, now_ms: i64) -> Vec<Call> {
        let names = self.history_workspaces();

        merged_calls(
            names
                .iter()
                .flat_map(|ws| self.calls_of(ws, tool, since_ms, now_ms)),
        )
    }
}
