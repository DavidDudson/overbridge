//! One workspace's checks for the window's header: what runs or waits now, and its latest runs.

use ob_checkq::ticket::file_name;
use ob_proto::gui::ws_checks::{WsCheck, WsCheckRun, WsChecks};
use ob_proto::history::HistoryRecord;
use ob_shellview::redact_command;
use ob_termtext::strip_control;

use crate::gui::wire_outcome;
use crate::queue::CheckRow;
use crate::recent::{RecentCheck, millis};

const SHOWN: usize = 4;

/// The latest runs a workspace's history holds, newest first. It reads from the end, so a long log
/// costs only its tail.
#[must_use]
pub fn latest_runs(history: &[u8], ws: &str) -> Vec<RecentCheck> {
    history
        .rsplit(|byte| *byte == b'\n')
        .map(String::from_utf8_lossy)
        .filter(|line| line.contains("check"))
        .filter_map(|line| match serde_json::from_str(line.trim_end()) {
            Ok(HistoryRecord::Check(check)) => Some(RecentCheck {
                ws: ws.to_owned(),
                record: *check,
                ctx: None,
                reuse: None,
            }),
            Ok(HistoryRecord::CheckReuse(hit)) => Some(RecentCheck::reused(ws, *hit)),
            _ => None,
        })
        .take(SHOWN)
        .collect()
}

fn check_of(row: &CheckRow, now_ms: i64) -> WsCheck {
    let ticket = &row.ticket;
    let at = |ms: i64| u64::try_from(ms).unwrap_or(0);
    let from_now = |ms: u64| at(now_ms).saturating_add(ms);
    let eta = row.eta;

    WsCheck {
        id: file_name(ticket),
        check: strip_control(&redact_command(&ticket.command)),
        repo: strip_control(&ticket.repo),
        queued_at_ms: at(ticket.queued_at_ms),
        running_since_ms: ticket.running_since_ms.filter(|_| row.running).map(at),
        estimate_ms: eta.and_then(|eta| eta.run_ms),
        similar: eta.is_some_and(|eta| eta.similar),
        start_at_ms: eta
            .filter(|_| !row.running)
            .and_then(|eta| eta.start_ms)
            .map(from_now),
        done_at_ms: eta.and_then(|eta| eta.done_ms).map(from_now),
    }
}

/// `rows` is the whole queue, so each ETA counts the checks of other workspaces.
#[must_use]
pub fn ws_model(rows: &[CheckRow], runs: &[RecentCheck], ws: &str, now_ms: i64) -> WsChecks {
    WsChecks {
        checks: rows
            .iter()
            .filter(|row| row.ticket.ws == ws)
            .map(|row| check_of(row, now_ms))
            .collect(),
        recent: runs
            .iter()
            .map(|run| WsCheckRun {
                check: strip_control(&run.record.command),
                repo: strip_control(&run.record.repo),
                ended_at_ms: run.record.at,
                waited_ms: millis(&run.record.queued_ms),
                ran_ms: millis(&run.record.run_ms),
                outcome: wire_outcome(run.outcome()),
            })
            .collect(),
    }
}
