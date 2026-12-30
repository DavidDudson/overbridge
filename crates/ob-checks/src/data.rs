use crate::ws::{latest_runs, ws_model};
use ob_proto::gui::ws_checks::WsChecks;
use std::fmt;
use std::path::PathBuf;

use ob_checkq::predict::Predictor;
use ob_checkq::run::stop_ticket;
use ob_checkq::ticket::{
    OverridesError, Ticket, file_name, read_overrides, read_overrides_for_write, read_tickets,
    split_queue, write_overrides,
};
use ob_fs::FsError;
use ob_history::calls::{Call, CallFold};
use ob_history::record::Record;
use ob_history::store::{Files, Logs as _, workspaces};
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
/// How long after a call closed a run that ended inside it may still be logged.
const LATE_RUN_MS: f64 = 60_000.0;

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
        Self { meta, alive }
    }

    fn queue_dir(&self) -> PathBuf {
        self.meta.join("check-queue")
    }

    /// `ws`'s running and queued checks and its latest runs.
    #[must_use]
    pub fn ws_checks(&mut self, ws: &str, now_ms: i64) -> WsChecks {
        let rows = self.queue(now_ms).rows;
        let runs = latest_runs(&Files(&self.meta).lines(HISTORY, ws), ws);

        ws_model(&rows, &runs, ws, now_ms)
    }

    fn history(&self, mut rows: WsHistory, ws: &str, since_ms: i64) -> WsHistory {
        let bytes = Files(&self.meta).lines(HISTORY, ws);
        rows.push(&bytes, since_ms);

        rows
    }
}

/// The workspaces whose history rows are read one at a time, so a holder re-reads only the logs that
/// changed and no read holds every workspace's records at once.
pub trait PerWorkspace {
    /// The workspaces with history, in name order.
    fn history_workspaces(&self) -> Vec<String>;
}

/// One workspace's history rows, folded from its log's lines in file order: all of them, then each
/// append.
#[derive(Debug, Clone)]
pub struct WsHistory {
    ws: String,
    tool: Tool,
    /// The calls of `tool`; for runs, the Bash calls that ran a check.
    calls: CallFold,
    runs: Option<Vec<RecentCheck>>,
}

impl WsHistory {
    #[must_use]
    pub fn of_calls(ws: &str, tool: Tool) -> Self {
        Self {
            ws: ws.to_owned(),
            tool,
            calls: CallFold::default(),
            runs: None,
        }
    }

    #[must_use]
    pub fn of_runs(ws: &str) -> Self {
        Self {
            runs: Some(Vec::new()),
            ..Self::of_calls(ws, Tool::Bash)
        }
    }

    /// Fold the lines of `bytes`, keeping what the window from `since_ms` can still list.
    pub fn push(&mut self, bytes: &[u8], since_ms: i64) {
        let since = ob_history::num::to_f64(since_ms);
        let from = u64::try_from(since_ms).unwrap_or(0);
        for line in bytes.split(|byte| *byte == b'\n') {
            let line = String::from_utf8_lossy(line);
            let line = line.trim_end();
            if let Ok(record) = serde_json::from_str::<Record>(line)
                && record.at() >= since
            {
                self.calls.push(&self.ws, self.tool, &record);
            }
            if let Some(runs) = &mut self.runs
                && line.contains("check")
                && let Ok(record) = serde_json::from_str::<HistoryRecord>(line)
            {
                let run = match record {
                    HistoryRecord::Check(check) => Some(RecentCheck {
                        ws: self.ws.clone(),
                        ctx: None,
                        record: *check,
                        reuse: None,
                    }),
                    HistoryRecord::CheckReuse(hit) => Some(RecentCheck::reused(&self.ws, *hit)),
                    HistoryRecord::Turn(_)
                    | HistoryRecord::Claude(_)
                    | HistoryRecord::Usage(_)
                    | HistoryRecord::Context(_)
                    | HistoryRecord::Subagent(_)
                    | HistoryRecord::Review(_)
                    | HistoryRecord::ReviewOutcome(_)
                    | HistoryRecord::Stage(_)
                    | HistoryRecord::Tasks(_)
                    | HistoryRecord::Reclaim(_)
                    | HistoryRecord::Denial(_)
                    | HistoryRecord::Audit(_)
                    | HistoryRecord::Request(_)
                    | HistoryRecord::Hook(_)
                    | HistoryRecord::Job(_)
                    | HistoryRecord::Call(_)
                    | HistoryRecord::EngineError(_)
                    | HistoryRecord::UsageSample(_)
                    | HistoryRecord::MachineSample(_)
                    | HistoryRecord::Spawns(_)
                    | HistoryRecord::LimitSample(_)
                    | HistoryRecord::Unknown(_) => None,
                };
                runs.extend(run.filter(|run| run.record.at >= from));
            }
        }
        let Some(runs) = &mut self.runs else {
            self.calls.retain(LIMIT, |call| call.start >= since);
            return;
        };
        runs.retain(|run| run.record.at >= from);
        let mut at: Vec<f64> = runs
            .iter()
            .map(|run| ob_history::num::to_f64(run.record.at))
            .collect();
        at.sort_by(f64::total_cmp);
        // a run is logged just after it ends, so a call that closed beside it may be folded first
        let newest = self.calls.calls(0.0).filter_map(|call| call.end);
        let settled = newest.fold(0.0, f64::max) - LATE_RUN_MS;
        self.calls.retain(usize::MAX, |call| {
            if call.end.is_some_and(|end| end >= settled) {
                return call.start >= since;
            }
            let first = at.partition_point(|at| *at < call.start);
            call.start >= since
                && call
                    .end
                    .is_some_and(|end| at.get(first).is_some_and(|at| *at <= end))
        });
    }

    /// The newest calls, newest first, as many as a table lists; an open one only while young at
    /// `now_ms`.
    #[must_use]
    pub fn calls(&self, now_ms: i64) -> Vec<Call> {
        let mut calls: Vec<Call> = self
            .calls
            .calls(ob_history::num::to_f64(now_ms))
            .cloned()
            .collect();
        calls.sort_by(|first, second| second.start.total_cmp(&first.start));
        calls.truncate(LIMIT);

        calls
    }

    /// Every run, in file order, with the context of the Bash call it ran in.
    #[must_use]
    pub fn runs(&self) -> Vec<RecentCheck> {
        // an open call has no end yet, so none of them holds a run
        let bash: Vec<&Call> = self.calls.calls(0.0).collect();

        self.runs
            .iter()
            .flatten()
            .map(|run| RecentCheck {
                ctx: context_of(&bash, run.record.at),
                ..run.clone()
            })
            .collect()
    }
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
}

fn context_of(bash: &[&Call], at: u64) -> Option<ContextCall> {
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
            &Predictor::read(&self.meta),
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

        merged_runs(
            names
                .iter()
                .flat_map(|ws| self.history(WsHistory::of_runs(ws), ws, since_ms).runs()),
        )
    }

    fn calls(&mut self, tool: Tool, since_ms: i64, now_ms: i64) -> Vec<Call> {
        let names = self.history_workspaces();

        merged_calls(names.iter().flat_map(|ws| {
            self.history(WsHistory::of_calls(ws, tool), ws, since_ms)
                .calls(now_ms)
        }))
    }
}
