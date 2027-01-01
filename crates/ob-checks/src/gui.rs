use std::collections::BTreeSet;

use num_traits::ToPrimitive as _;
use ob_checkq::estimate::format_duration;
use ob_checkq::ticket::file_name;
use ob_history::calls::Call;
use ob_history::calls::filtered;
use ob_history::filter::Criteria;
use ob_history::num::to_f64;
use ob_proto::gui::Figure;
use ob_proto::gui::checks::{
    CheckOutcome, Checks, Column as ChecksColumn, Row as ChecksRow, SortValue as ChecksSort,
    Tone as ChecksTone, ViewName as ChecksViewName,
};
use ob_table::{Cell, Column, Kind, Outcome};

use crate::calls::{call_cells, took_ms};
use crate::commands::{CommandRow, command_columns, command_rows};
use crate::queue::queue_cells;
use crate::recent::{millis, recent_cells};
use crate::targets::{TargetRow, target_columns, target_rows};
use crate::trends::trends;
use crate::{
    CALLS_WINDOW_MS, CheckRow, RECENT_WINDOW_MS, RecentCheck, SHOWN_RUNS, Source, Tool,
    call_columns, call_key, filter_checks, queue_columns, recent_columns, recent_key,
};

const RETRIED: Criteria = Criteria {
    slower_than_ms: None,
    failed: false,
    retried: true,
    larger_than_chars: None,
    outcome: None,
};

fn since(window: &str, now: i64) -> i64 {
    let back = match window {
        "1h" => CALLS_WINDOW_MS,
        "24h" => RECENT_WINDOW_MS,
        "7d" => RECENT_WINDOW_MS.saturating_mul(7),
        _ => return 0,
    };

    now.saturating_sub(back)
}

fn columns<T>(columns: &[Column<T>]) -> Vec<ChecksColumn> {
    columns
        .iter()
        .map(|column| ChecksColumn {
            label: column.label.to_owned(),
            numeric: column.kind == Kind::Number,
            starts_asc: column.starts_asc,
        })
        .collect()
}

fn sorts<T>(columns: &[Column<T>], row: &T) -> Vec<Option<ChecksSort>> {
    columns
        .iter()
        .map(|column| {
            (column.value)(row).map(|cell| match cell {
                Cell::Number(value) => ChecksSort::Number(Figure::from(to_f64(value))),
                Cell::Float(value) => ChecksSort::Number(Figure::from(value)),
                Cell::Text(text) => ChecksSort::Text(text),
            })
        })
        .collect()
}

/// Running longer than its own command's past runs took.
fn past_estimate(row: &CheckRow, now: i64) -> bool {
    let estimate = row
        .eta
        .filter(|eta| !eta.similar)
        .and_then(|eta| eta.run_ms);

    row.running
        && row
            .ticket
            .running_since_ms
            .zip(estimate)
            .is_some_and(|(since, run)| {
                u64::try_from(now.saturating_sub(since)).is_ok_and(|ran| ran > run)
            })
}

fn queue_row(row: &CheckRow, columns: &[Column<CheckRow>], now: i64) -> ChecksRow {
    let late = past_estimate(row, now);
    let mut cells: Vec<String> = queue_cells(row, now).into();

    if let Some(state) = cells.get_mut(3).filter(|_| late) {
        state.push_str(" late");
    }

    ChecksRow {
        key: file_name(&row.ticket),
        cells,
        sort: sorts(columns, row),
        tone: match (row.running, late) {
            (true, true) => ChecksTone::Warn,
            (true, false) => ChecksTone::Running,
            (false, _) => ChecksTone::Plain,
        },
        running: row.running,
        failed: false,
        retried: false,
        ms: None,
        chars: None,
        outcome: None,
        series: None,
        group: None,
        spread: None,
    }
}

pub(crate) const fn wire_outcome(outcome: Outcome) -> CheckOutcome {
    match outcome {
        Outcome::Passed => CheckOutcome::Passed,
        Outcome::Failed => CheckOutcome::Failed,
        Outcome::NeverRan => CheckOutcome::NeverRan,
        Outcome::TimedOut => CheckOutcome::TimedOut,
        Outcome::Stalled => CheckOutcome::Stalled,
        Outcome::Killed => CheckOutcome::Killed,
        Outcome::MissingTool => CheckOutcome::MissingTool,
        Outcome::Reused => CheckOutcome::Reused,
        Outcome::Replayed => CheckOutcome::Replayed,
    }
}

fn run_row(
    row: &RecentCheck,
    columns: &[Column<RecentCheck>],
    retried: &BTreeSet<String>,
    now: i64,
) -> ChecksRow {
    let ended = row.outcome();
    let key = recent_key(row);

    ChecksRow {
        cells: recent_cells(row, now).into(),
        sort: sorts(columns, row),
        tone: match ended {
            Outcome::Passed => ChecksTone::Ok,
            Outcome::Failed
            | Outcome::TimedOut
            | Outcome::Stalled
            | Outcome::MissingTool
            | Outcome::Replayed => ChecksTone::Failed,
            Outcome::NeverRan => ChecksTone::Warn,
            Outcome::Killed | Outcome::Reused => ChecksTone::Muted,
        },
        running: false,
        failed: ended.not_ok(),
        outcome: Some(wire_outcome(ended)),
        retried: retried.contains(&key),
        ms: Some(millis(&row.record.run_ms)),
        chars: None,
        series: None,
        group: None,
        spread: None,
        key,
    }
}

fn call_row(
    call: &Call,
    columns: &[Column<Call>],
    retried: &BTreeSet<String>,
    all: bool,
    now: i64,
) -> ChecksRow {
    let key = call_key(call);
    let cells = call_cells(call, now)
        .into_iter()
        .enumerate()
        .filter(|(at, _)| all || *at != 2)
        .map(|(_, cell)| cell)
        .collect();

    ChecksRow {
        cells,
        sort: sorts(columns, call),
        tone: match (call.end, call.failed) {
            (None, _) => ChecksTone::Running,
            (_, true) => ChecksTone::Failed,
            _ => ChecksTone::Ok,
        },
        running: call.end.is_none(),
        failed: call.failed,
        retried: retried.contains(&key),
        ms: took_ms(call).and_then(|ms| ms.max(0.0).to_u64()),
        chars: (call.out.is_some() || call.err.is_some())
            .then(|| Figure::from(call.out.unwrap_or(0.0) + call.err.unwrap_or(0.0))),
        outcome: None,
        series: None,
        group: None,
        spread: None,
        key,
    }
}

fn queue(source: &mut dyn Source, window: Option<&str>, now: i64) -> Checks {
    let from = since(window.unwrap_or("24h"), now);
    let finished = source.checks(from, now);
    let data = source.queue(now);
    let shown = queue_columns();

    Checks {
        view: ChecksViewName::Queue,
        window: None,
        columns: columns(&shown),
        rows: data
            .rows
            .iter()
            .map(|row| queue_row(row, &shown, now))
            .collect(),
        clear: data
            .estimates
            .clear_ms
            .filter(|ms| *ms > 0)
            .map(format_duration),
        fault: data.fault,
        trends: Some(trends(&finished, from, now)),
    }
}

fn runs(source: &mut dyn Source, window: Option<&str>, now: i64) -> Checks {
    let window = window.unwrap_or("24h");
    let from = since(window, now);
    let mut found = source.checks(from, now);
    let drawn = trends(&found, from, now);
    found.truncate(SHOWN_RUNS);
    let retried: BTreeSet<String> = filter_checks(&found, &RETRIED)
        .iter()
        .map(recent_key)
        .collect();
    let shown = recent_columns();

    Checks {
        view: ChecksViewName::Runs,
        window: Some(window.to_owned()),
        columns: columns(&shown),
        rows: found
            .iter()
            .map(|row| run_row(row, &shown, &retried, now))
            .collect(),
        clear: None,
        fault: None,
        trends: Some(drawn),
    }
}

fn target_row(row: &TargetRow, columns: &[Column<TargetRow>], now: i64) -> ChecksRow {
    let ago = u64::try_from(now.saturating_sub(row.last_ms)).unwrap_or(0);
    let change = row
        .change_percent
        .map_or_else(|| "-".to_owned(), |change| format!("{change:+.0}%"));

    ChecksRow {
        key: format!("{}@{}", row.tool, row.target),
        cells: vec![
            row.target.clone(),
            row.tool.clone(),
            row.runs.to_string(),
            format!("{:.0}%", row.failed_percent),
            format_duration(row.mean_ms.to_u64().unwrap_or(0)),
            change,
            format_duration(ago),
        ],
        sort: sorts(columns, row),
        tone: if row.last_failed {
            ChecksTone::Failed
        } else {
            ChecksTone::Plain
        },
        running: false,
        failed: row.failed_percent > 0.0,
        retried: false,
        ms: row.mean_ms.to_u64(),
        chars: None,
        series: Some(row.series.clone()),
        outcome: None,
        group: None,
        spread: None,
    }
}

fn command_row(row: &CommandRow, columns: &[Column<CommandRow>]) -> ChecksRow {
    let time = |ms: Option<f64>| {
        ms.and_then(|ms| ms.to_u64())
            .map_or_else(|| "-".to_owned(), format_duration)
    };
    let load = row
        .load
        .map_or_else(|| "-".to_owned(), |load| format!("{load:.0}%"));

    ChecksRow {
        key: format!("{}:{}:{}", row.grouping.as_str(), row.repo, row.command),
        cells: vec![
            row.repo.clone(),
            row.runs.to_string(),
            format!("{:.0}%", row.failed_percent),
            time(row.mean_ms),
            time(row.p50_ms),
            time(row.p90_ms),
            time(row.p95_ms),
            load,
            row.command.clone(),
        ],
        sort: sorts(columns, row),
        tone: if row.last_failed {
            ChecksTone::Failed
        } else {
            ChecksTone::Plain
        },
        running: false,
        failed: row.failed_percent > 0.0,
        retried: false,
        ms: row.p50_ms.and_then(|ms| ms.to_u64()),
        chars: None,
        series: None,
        outcome: None,
        group: Some(row.grouping),
        spread: Some(row.spread.clone()),
    }
}

fn commands(source: &mut dyn Source, window: Option<&str>, now: i64) -> Checks {
    let window = window.unwrap_or("7d");
    let from = since(window, now);
    let found = source.checks(from, now);
    let shown = command_columns();

    Checks {
        view: ChecksViewName::Commands,
        window: Some(window.to_owned()),
        columns: columns(&shown),
        rows: command_rows(&found, from, now)
            .iter()
            .map(|row| command_row(row, &shown))
            .collect(),
        clear: None,
        fault: None,
        trends: None,
    }
}

fn targets(source: &mut dyn Source, window: Option<&str>, now: i64) -> Checks {
    let window = window.unwrap_or("7d");
    let from = since(window, now);
    let found = source.checks(from, now);
    let shown = target_columns();

    Checks {
        view: ChecksViewName::Targets,
        window: Some(window.to_owned()),
        columns: columns(&shown),
        rows: target_rows(&found, from, now)
            .iter()
            .map(|row| target_row(row, &shown, now))
            .collect(),
        clear: None,
        fault: None,
        trends: None,
    }
}

fn calls(
    source: &mut dyn Source,
    view: ChecksViewName,
    tool: Tool,
    window: Option<&str>,
    now: i64,
) -> Checks {
    let window = window.unwrap_or("1h");
    let found = source.calls(tool, since(window, now), now);
    let retried: BTreeSet<String> = filtered(&found, &RETRIED).iter().map(call_key).collect();
    let all = tool == Tool::All;
    let shown = call_columns(all);

    Checks {
        view,
        window: Some(window.to_owned()),
        columns: columns(&shown),
        rows: found
            .iter()
            .map(|call| call_row(call, &shown, &retried, all, now))
            .collect(),
        clear: None,
        fault: None,
        trends: None,
    }
}

#[must_use]
pub fn model_of(
    source: &mut dyn Source,
    view: ChecksViewName,
    window: Option<&str>,
    now: i64,
) -> Option<Checks> {
    Some(match view {
        ChecksViewName::Queue => queue(source, window, now),
        ChecksViewName::Runs => runs(source, window, now),
        ChecksViewName::Targets => targets(source, window, now),
        ChecksViewName::Commands => commands(source, window, now),
        ChecksViewName::Bash => calls(source, view, Tool::Bash, window, now),
        ChecksViewName::Repl => calls(source, view, Tool::Repl, window, now),
        ChecksViewName::Tools => calls(source, view, Tool::All, window, now),
        ChecksViewName::Unknown => return None,
    })
}

#[cfg(test)]
mod tests {
    use ob_checkq::estimate::Eta;
    use ob_checkq::ticket::Ticket;
    use rstest::rstest;

    use super::past_estimate;
    use crate::queue::CheckRow;

    #[rstest]
    #[case::over(true, false, 11_000, true)]
    #[case::within(true, false, 10_000, false)]
    #[case::guessed_from_similar(true, true, 11_000, false)]
    #[case::waiting(false, false, 11_000, false)]
    fn a_running_check_is_late_past_its_own_estimate(
        #[case] running: bool,
        #[case] similar: bool,
        #[case] now: i64,
        #[case] late: bool,
    ) {
        let row = CheckRow {
            ticket: Ticket {
                pid: 1,
                ws: String::new(),
                repo: String::new(),
                command: String::new(),
                queued_at_ms: 0,
                priority: None,
                rank: None,
                icon: None,
                heavy: None,
                peak_bytes: None,
                run_pid: None,
                running_since_ms: Some(0),
                hold: None,
                lane: None,
                requeued_at_ms: None,
                armada: None,
                behind: None,
                kind: None,
            },
            key: 0,
            running,
            order: 0,
            eta: Some(Eta {
                start_ms: None,
                done_ms: None,
                run_ms: Some(10_000),
                similar,
            }),
        };

        assert_eq!(past_estimate(&row, now), late);
    }
}
