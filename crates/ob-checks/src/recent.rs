//! The check runs view.

use std::collections::BTreeMap;

use ob_checkq::estimate::{format_duration, format_elapsed};
use ob_proto::history::{CheckRecord, CheckReuseRecord, FailReason, ReuseOutcome};
use ob_table::{Cell, Column, Kind, Outcome, mark_cell, pass_pct, sort_title};
use ob_termtext::{
    Color, box_bottom, box_row, box_top, cell, colorize, dim, fit, inverse, strip_control,
};
use serde::Deserialize;

use crate::CHECKS_CHROME;
use crate::queue::{ChecksView, footer};
use crate::text::{column, token_text};

/// How long the recent view looks back.
pub const RECENT_WINDOW_MS: i64 = 24 * 60 * 60_000;

const RECENT_EMPTY: &str = "no checks finished in this window";
pub(crate) const RECENT_LEGEND: &str = "j/k select   g/G ends   </> column   / filter   v view   S asc/desc   r refresh   q quit   t threshold   w window";

const AGO_COLUMNS: usize = 10;
const WS_COLUMNS: usize = 24;
const REPO_COLUMNS: usize = 14;
const RESULT_COLUMNS: usize = 11;
const TIME_COLUMNS: usize = 7;
const CTX_COLUMNS: usize = 7;

/// What a Bash call added to the context.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct ContextCall {
    #[serde(default)]
    pub added: Option<i64>,
}

/// One finished check run, with the workspace whose history holds it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RecentCheck {
    pub ws: String,
    pub record: CheckRecord,
    /// Its place in the context, when its turn's transcript was read.
    #[serde(default)]
    pub ctx: Option<ContextCall>,
    /// How a store answered the call, for a row that ran nothing; `record` then has no times.
    #[serde(default)]
    pub reuse: Option<ReuseOutcome>,
}

impl RecentCheck {
    /// The row of a check answered from the pass or failure store.
    #[must_use]
    pub fn reused(ws: &str, record: CheckReuseRecord) -> Self {
        let replayed = record.outcome == ReuseOutcome::Replayed;

        Self {
            ws: ws.to_owned(),
            ctx: None,
            reuse: Some(record.outcome),
            record: CheckRecord {
                at: record.at,
                repo: record.repo,
                command: record.command,
                full: record.full,
                group: record.group,
                cls: record.cls,
                classifier: record.classifier,
                queued_ms: 0.into(),
                waits_ms: None,
                head_ms: None,
                heavy: None,
                run_ms: 0.into(),
                exit: i64::from(replayed),
                killed: None,
                limit_s: None,
                nx: None,
                peak_bytes: None,
                cpu_ms: None,
                gpu_ms: None,
                reason: None,
                failed_tests: None,
                tree: None,
                dir: None,
                tool: None,
                targets: None,
                counts: None,
                mode: None,
                detached: None,
                load_percent: None,
                extra: serde_json::Map::new(),
            },
        }
    }

    #[must_use]
    pub fn outcome(&self) -> Outcome {
        match self.reuse {
            Some(ReuseOutcome::Replayed) => Outcome::Replayed,
            Some(ReuseOutcome::Reused) => Outcome::Reused,
            None => Outcome::of(self.record.exit, self.record.killed == Some(true)),
        }
    }
}

/// Stable across re-reads, so the cursor can stay on the run.
#[must_use]
pub fn recent_key(row: &RecentCheck) -> String {
    format!("{}@{}", row.ws, row.record.at)
}

fn outcome_text(row: &RecentCheck) -> String {
    match row.outcome() {
        Outcome::Passed => "✓ ok".to_owned(),
        Outcome::Failed => failed_text(&row.record),
        Outcome::TimedOut => "⏱ timeout".to_owned(),
        Outcome::Stalled => "⏸ stalled".to_owned(),
        Outcome::NeverRan => "⧗ gave up".to_owned(),
        Outcome::Killed => "■ killed".to_owned(),
        Outcome::MissingTool => "✗ no tool".to_owned(),
        Outcome::Reused => "↺ reused".to_owned(),
        Outcome::Replayed => "↺ replayed".to_owned(),
    }
}

/// The reason's word; none for a record with no known reason.
const fn reason_word(reason: Option<&FailReason>) -> Option<&'static str> {
    match reason {
        Some(FailReason::Compile) => Some("compile"),
        Some(FailReason::Test) => Some("test"),
        Some(FailReason::Lint) => Some("lint"),
        Some(FailReason::Budget) => Some("budget"),
        Some(FailReason::Environment) => Some("env"),
        Some(FailReason::Empty) => Some("empty"),
        Some(FailReason::Unknown | FailReason::Unrecognized(_)) | None => None,
    }
}

/// The reason leads, so sorting on the column groups failures by it.
fn failed_text(record: &CheckRecord) -> String {
    let count = record.failed_tests.as_ref().map(millis);

    match (reason_word(record.reason.as_ref()), count) {
        // a longer count would push the next columns right
        (Some(word), Some(10_000..)) => format!("✗ {word} 10k+"),
        (Some(word), Some(count)) => format!("✗ {word} {count}"),
        (Some(word), None) => format!("✗ {word}"),
        (None, _) => format!("✗ exit {}", record.exit),
    }
}

const fn failed_run(outcome: Outcome) -> bool {
    matches!(
        outcome,
        Outcome::Failed | Outcome::MissingTool | Outcome::Replayed
    )
}

/// ` (2 test, 1 unknown, 1 stopped)` over the runs that did not pass, or nothing when no failed run
/// has a known reason.
fn reason_counts(rows: &[RecentCheck]) -> String {
    let words: Vec<Option<&str>> = rows
        .iter()
        .filter(|row| failed_run(row.outcome()))
        .map(|row| reason_word(row.record.reason.as_ref()))
        .collect();

    if words.iter().all(Option::is_none) {
        return String::new();
    }
    let mut counts: BTreeMap<(bool, &str), usize> = BTreeMap::new();

    for word in words {
        // unknown sorts last
        let key = word.map_or((true, "unknown"), |word| (false, word));
        let count = counts.entry(key).or_default();
        *count = count.saturating_add(1);
    }
    let stopped = rows
        .iter()
        .filter(|row| row.outcome().not_ok() && !failed_run(row.outcome()))
        .count();
    let parts: Vec<String> = counts
        .into_iter()
        .map(|((_, word), count)| format!("{count} {word}"))
        .chain((stopped > 0).then(|| format!("{stopped} stopped")))
        .collect();

    format!(" ({})", parts.join(", "))
}

fn outcome_color(row: &RecentCheck) -> Color {
    match row.outcome() {
        Outcome::Passed => Color::Green,
        Outcome::Failed
        | Outcome::TimedOut
        | Outcome::Stalled
        | Outcome::MissingTool
        | Outcome::Replayed => Color::Red,
        Outcome::NeverRan => Color::Yellow,
        Outcome::Killed | Outcome::Reused => Color::Grey,
    }
}

fn millis_i64(number: &serde_json::Number) -> i64 {
    number.as_i64().unwrap_or(0)
}

pub(crate) fn millis(number: &serde_json::Number) -> u64 {
    number.as_u64().unwrap_or(0)
}

fn added_text(row: &RecentCheck) -> String {
    row.ctx
        .as_ref()
        .and_then(|ctx| ctx.added)
        .map_or_else(|| "-".to_owned(), |added| format!("+{}", token_text(added)))
}

pub(crate) fn command_of(record: &CheckRecord) -> &str {
    record.full.as_deref().unwrap_or(&record.command)
}

/// `ended` sorts by time, so its first press lists the newest first.
#[must_use]
pub fn recent_columns() -> [Column<RecentCheck>; 8] {
    [
        Column {
            id: "ended",
            label: "ended",
            kind: Kind::Number,
            starts_asc: true,
            value: |row| {
                i64::try_from(row.record.at)
                    .ok()
                    .map(|at| Cell::Number(at.saturating_neg()))
            },
        },
        Column {
            id: "workspace",
            label: "workspace",
            kind: Kind::Text,
            starts_asc: false,
            value: |row| Some(Cell::Text(row.ws.clone())),
        },
        Column {
            id: "repo",
            label: "repo",
            kind: Kind::Text,
            starts_asc: false,
            value: |row| Some(Cell::Text(row.record.repo.clone())),
        },
        Column {
            id: "result",
            label: "result",
            kind: Kind::Text,
            starts_asc: false,
            value: |row| Some(Cell::Text(outcome_text(row))),
        },
        Column {
            id: "wait",
            label: "wait",
            kind: Kind::Number,
            starts_asc: false,
            value: |row| Some(Cell::Number(millis_i64(&row.record.queued_ms))),
        },
        Column {
            id: "run",
            label: "run",
            kind: Kind::Number,
            starts_asc: false,
            value: |row| Some(Cell::Number(millis_i64(&row.record.run_ms))),
        },
        Column {
            id: "context",
            label: "context",
            kind: Kind::Number,
            starts_asc: false,
            value: |row| row.ctx.as_ref().and_then(|ctx| ctx.added).map(Cell::Number),
        },
        Column {
            id: "command",
            label: "command",
            kind: Kind::Text,
            starts_asc: false,
            value: |row| Some(Cell::Text(command_of(&row.record).to_owned())),
        },
    ]
}

fn since(now: i64, at: u64) -> String {
    format_elapsed(now.saturating_sub(i64::try_from(at).unwrap_or(i64::MAX)))
}

pub(crate) fn recent_cells(row: &RecentCheck, now: i64) -> [String; 8] {
    let record = &row.record;
    let run = millis(&record.run_ms);

    [
        format!("{} ago", since(now, record.at)),
        strip_control(&row.ws),
        strip_control(&record.repo),
        outcome_text(row),
        format_duration(millis(&record.queued_ms)),
        if run == 0 {
            "-".to_owned()
        } else {
            format_duration(run)
        },
        added_text(row),
        strip_control(command_of(record)),
    ]
}

fn row_text(row: &RecentCheck, now: i64) -> String {
    let [ago, _, _, result, wait, run, added, command] = recent_cells(row, now);

    [
        cell(&ago, AGO_COLUMNS),
        column(&row.ws, WS_COLUMNS),
        column(&row.record.repo, REPO_COLUMNS),
        cell(&result, RESULT_COLUMNS),
        cell(&wait, TIME_COLUMNS),
        cell(&run, TIME_COLUMNS),
        cell(&added, CTX_COLUMNS),
        command,
    ]
    .join(" ")
}

/// The bottom border's totals.
#[must_use]
pub fn recent_totals(rows: &[RecentCheck]) -> String {
    let failed = rows.iter().filter(|row| row.outcome().not_ok()).count();
    let rate = pass_pct(rows.iter().map(RecentCheck::outcome))
        .map_or_else(String::new, |pct| format!(" · {pct}% passed"));
    let run: u64 = rows.iter().map(|row| millis(&row.record.run_ms)).sum();
    let queued: u64 = rows.iter().map(|row| millis(&row.record.queued_ms)).sum();

    format!(
        "{} runs{rate} · {failed} not ok{} · ran {} · waited {}",
        rows.len(),
        reason_counts(rows),
        format_duration(run),
        format_duration(queued)
    )
}

/// Finished runs, in the order given.
#[must_use]
pub fn render_recent(rows: &[RecentCheck], view: &ChecksView<'_>) -> Vec<String> {
    let inner = view.width.saturating_sub(4);
    let body = view.height.saturating_sub(CHECKS_CHROME).max(1);
    let sort = view.sort;
    let mark = |label: &str, width: usize, id: &str| {
        mark_cell(&cell(label, width), label, sort, id, false)
    };
    let head = [
        mark("ended", AGO_COLUMNS, "ended"),
        mark("workspace", WS_COLUMNS, "workspace"),
        mark("repo", REPO_COLUMNS, "repo"),
        mark("result", RESULT_COLUMNS, "result"),
        mark("wait", TIME_COLUMNS, "wait"),
        mark("run", TIME_COLUMNS, "run"),
        mark("context", CTX_COLUMNS, "context"),
        mark_cell("command", "command", sort, "command", true),
    ]
    .join(" ");

    let visible: Vec<&RecentCheck> = rows.iter().skip(view.offset).take(body).collect();
    let mut lines: Vec<String> = visible
        .iter()
        .enumerate()
        .map(|(at, row)| {
            let text = fit(&row_text(row, view.now), inner);

            box_row(&if view.offset.saturating_add(at) == view.selected {
                inverse(&text)
            } else {
                colorize(&text, outcome_color(row))
            })
        })
        .collect();

    let empty = if view.filter_note.is_empty() {
        RECENT_EMPTY.to_owned()
    } else {
        format!("no check runs match {}", view.filter_note)
    };

    for at in 0..body.saturating_sub(visible.len()) {
        lines.push(box_row(&if rows.is_empty() && at == 0 {
            dim(&fit(&empty, inner))
        } else {
            fit("", inner)
        }));
    }

    let filtered = if view.filter_note.is_empty() {
        String::new()
    } else {
        format!(
            " · {} · {} of {}",
            view.filter_note,
            rows.len(),
            view.total.unwrap_or(rows.len())
        )
    };
    let columns = recent_columns();
    let marked = sort.map_or_else(String::new, |_| {
        format!(" · {}", sort_title(sort, &columns))
    });
    let title = format!(
        "Recent checks ({}){filtered}{marked}",
        view.window_label.unwrap_or("24h")
    );
    let mut out = vec![
        box_top(&title, view.width),
        box_row(&dim(&fit(&head, inner))),
    ];

    out.extend(lines);
    out.push(box_row(&footer(view.message, RECENT_LEGEND, inner)));
    out.push(box_bottom(view.width, &recent_totals(rows), Color::Blue));

    out
}

#[cfg(test)]
mod tests {
    use ob_table::Outcome;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::{RecentCheck, recent_totals};

    fn run(at: u64, exit: i64, failure: &Value) -> RecentCheck {
        let mut record = json!({"at": at, "repo": "r", "command": "c", "cls": "test",
            "queuedMs": 0, "runMs": 1000, "exit": exit});
        if let (Some(record), Some(failure)) = (record.as_object_mut(), failure.as_object()) {
            record.extend(failure.clone());
        }
        serde_json::from_value(json!({"ws": "w", "record": record})).unwrap()
    }

    #[test]
    fn failures_are_named_and_counted_by_reason() {
        let rows = [
            run(1, 101, &json!({"reason": "test", "failedTests": 3})),
            run(2, 101, &json!({"reason": "compile"})),
            run(3, 101, &json!({})),
            run(4, 101, &json!({"reason": "from-a-newer-build"})),
            run(5, 0, &json!({})),
            run(6, 124, &json!({})),
            run(7, 101, &json!({"reason": "test", "failedTests": 10000})),
        ];
        let results: Vec<String> = rows.iter().map(super::outcome_text).collect();

        assert_eq!(
            results,
            [
                "✗ test 3",
                "✗ compile",
                "✗ exit 101",
                "✗ exit 101",
                "✓ ok",
                "⏱ timeout",
                "✗ test 10k+"
            ]
        );
        assert_eq!(
            recent_totals(&rows),
            "7 runs · 14% passed · 6 not ok (1 compile, 2 test, 2 unknown, 1 stopped) · ran 7s · waited 0s"
        );
    }

    #[test]
    fn a_reused_result_is_listed_but_leaves_the_pass_rate_alone() -> serde_json::Result<()> {
        let rows = ["reused", "replayed"]
            .into_iter()
            .map(|outcome| {
                serde_json::from_value(json!({
                    "at": 5, "repo": "web", "command": "c", "cls": "test", "outcome": outcome,
                }))
                .map(|hit| RecentCheck::reused("a", hit))
            })
            .collect::<serde_json::Result<Vec<_>>>()?;

        assert_eq!(
            rows.iter().map(RecentCheck::outcome).collect::<Vec<_>>(),
            [Outcome::Reused, Outcome::Replayed]
        );
        assert_eq!(
            recent_totals(&rows),
            "2 runs · 1 not ok · ran 0s · waited 0s"
        );

        Ok(())
    }
}
