//! The timeouts view: per repo and check command, how often the queue stopped a run, against its runs (`src/perf-timeouts.ts`).

use ob_history::num::{round_js, to_f64};
use ob_table::{Cell, Column, Kind, SortState, mark_cell, sort_rows, sort_title};
use ob_termtext::{Color, box_bottom, box_row, box_top, dim, fit, plural};
use serde::Deserialize;

use crate::frame::{ListCursor, VIEW_CHROME, ViewFrame, filler_rows, footer_row, selectable_rows};
use crate::text::{head, pad_end, pad_start};

/// Columns besides the command, with their separators.
const FIXED: usize = 71;

const LEGEND: &str = "j/k move   g/G ends   </> column   v view   s order   S asc/desc   r reload   q quit   w window";

/// One repo and check command folded from the window's check records.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TimeoutRow {
    pub repo: String,
    pub command: String,
    pub runs: i64,
    pub passed: i64,
    pub failed: i64,
    #[serde(rename = "timedOut")]
    pub timed_out: i64,
    pub stalled: i64,
    #[serde(rename = "gaveUp")]
    pub gave_up: i64,
    pub killed: i64,
    pub stopped: i64,
    #[serde(rename = "hitPct")]
    pub hit_pct: i64,
    /// The longest time limit a run had, in seconds.
    #[serde(rename = "limitS")]
    pub limit_s: Option<f64>,
    #[serde(rename = "slowestPassMs")]
    pub slowest_pass_ms: Option<i64>,
    #[serde(rename = "p95RunMs")]
    pub p95_run_ms: Option<f64>,
    #[serde(rename = "lastStopAt")]
    pub last_stop_at: Option<i64>,
}

const fn count(value: i64) -> Cell {
    Cell::Number(value)
}

/// The timeouts view's columns: what the header cells are and how each sorts.
pub const TIMEOUT_COLUMNS: [Column<TimeoutRow>; 10] = [
    Column {
        id: "repo",
        label: "repo",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.repo.clone())),
    },
    Column {
        id: "command",
        label: "command",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.command.clone())),
    },
    Column {
        id: "runs",
        label: "runs",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(count(row.runs)),
    },
    Column {
        id: "timeout",
        label: "timeout",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(count(row.timed_out)),
    },
    Column {
        id: "stall",
        label: "stall",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(count(row.stalled)),
    },
    Column {
        id: "gaveup",
        label: "gave up",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(count(row.gave_up)),
    },
    Column {
        id: "hit",
        label: "hit%",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(count(row.hit_pct)),
    },
    Column {
        id: "limit",
        label: "limit",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| row.limit_s.map(Cell::Float),
    },
    Column {
        id: "slowest",
        label: "slowest ok",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| row.slowest_pass_ms.map(Cell::Number),
    },
    Column {
        id: "last",
        label: "last",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| row.last_stop_at.map(Cell::Number),
    },
];

/// The columns `s` steps through, in order.
pub const TIMEOUT_PRESETS: [&str; 6] = ["timeout", "hit", "gaveup", "stall", "runs", "last"];

/// The sort the view starts in: most stopped first.
pub const TIMEOUT_DEFAULT: SortState = SortState {
    column: "timeout",
    desc: true,
};

/// The rows ordered by `sort` (the default when there is none); equal rows keep the order they come in.
#[must_use]
pub fn list_timeouts(rows: &[TimeoutRow], sort: Option<SortState>) -> Vec<TimeoutRow> {
    sort_rows(rows, &TIMEOUT_COLUMNS, sort.or(Some(TIMEOUT_DEFAULT)))
}

fn secs(millis: Option<f64>) -> String {
    millis.map_or_else(
        || "-".to_owned(),
        |value| format!("{}s", ob_history::num::js_str(round_js(value / 1000.0))),
    )
}

/// `Math.round` of a non-negative quotient.
const fn rounded(numerator: i64, divisor: i64) -> i64 {
    numerator
        .saturating_add(divisor.div_euclid(2))
        .div_euclid(divisor)
}

fn ago(ms: i64) -> String {
    let minutes = rounded(ms.max(0), 60_000);

    if minutes < 60 {
        format!("{minutes}m")
    } else if minutes < 1440 {
        format!("{}h", rounded(minutes, 60))
    } else {
        format!("{}d", rounded(minutes, 1440))
    }
}

fn command_width(inner: usize) -> usize {
    inner.saturating_sub(FIXED).max(8)
}

fn table_line(row: &TimeoutRow, inner: usize, now: i64) -> String {
    let width = command_width(inner);
    let last = row.last_stop_at.filter(|at| *at != 0).map_or_else(
        || "    -".to_owned(),
        |at| pad_start(&ago(now.saturating_sub(at)), 5),
    );

    [
        pad_end(&head(&row.repo, 12), 12),
        pad_end(&head(&row.command, width), width),
        pad_start(&row.runs.to_string(), 5),
        pad_start(&row.timed_out.to_string(), 7),
        pad_start(&row.stalled.to_string(), 5),
        pad_start(&row.gave_up.to_string(), 7),
        pad_start(&format!("{}%", row.hit_pct), 5),
        pad_start(&secs(row.limit_s.map(|limit| limit * 1000.0)), 6),
        pad_start(&secs(row.slowest_pass_ms.map(to_f64)), 10),
        last,
    ]
    .join(" ")
}

fn header_line(sort: Option<SortState>, width: usize) -> String {
    let cell = |label: &str, padded: String, id: &str| mark_cell(&padded, label, sort, id, false);

    [
        cell("repo", pad_end("repo", 12), "repo"),
        cell("command", pad_end("command", width), "command"),
        cell("runs", pad_start("runs", 5), "runs"),
        cell("timeout", pad_start("timeout", 7), "timeout"),
        cell("stall", pad_start("stall", 5), "stall"),
        cell("gave up", pad_start("gave up", 7), "gaveup"),
        cell("hit%", pad_start("hit%", 5), "hit"),
        cell("limit", pad_start("limit", 6), "limit"),
        cell("slowest ok", pad_start("slowest ok", 10), "slowest"),
        cell("last", pad_start("last", 5), "last"),
    ]
    .join(" ")
}

/// The timeouts view as screen rows; `suggest` gives the rule to raise for the selected row when it hit its time limit. `now` is epoch ms.
#[must_use]
pub fn render_timeouts(
    list: &[TimeoutRow],
    cursor: ListCursor,
    frame: &ViewFrame<'_>,
    suggest: impl Fn(&TimeoutRow) -> String,
    now: i64,
) -> Vec<String> {
    let sort = frame.sort;
    let inner = frame.width.saturating_sub(4);
    let body = frame.height.saturating_sub(VIEW_CHROME).max(1);
    let title = sort_title(sort, &TIMEOUT_COLUMNS);
    let title = if title.is_empty() {
        "default order"
    } else {
        &title
    };
    let selected = list.get(cursor.selected);
    let visible: Vec<String> = list
        .iter()
        .skip(cursor.offset)
        .take(body)
        .map(|row| table_line(row, inner, now))
        .collect();
    let total: i64 = list.iter().map(|row| row.runs).sum();
    let stopped: i64 = list.iter().map(|row| row.stopped).sum();
    let advice = selected
        .filter(|row| row.timed_out > 0)
        .map(&suggest)
        .filter(|rule| !rule.is_empty())
        .map_or_else(String::new, |rule| {
            format!("raise it (root config.yml): {rule}")
        });
    let facts = selected.map_or_else(String::new, |row| {
        format!(
            "p95 run {}, {} passed, {} failed, {} killed",
            secs(row.p95_run_ms),
            row.passed,
            row.failed,
            row.killed
        )
    });
    let mut rows = vec![
        box_top(
            &format!(
                "Check timeouts and push back · {} · {title}",
                frame.window_label
            ),
            frame.width,
        ),
        box_row(&dim(&fit(&header_line(sort, command_width(inner)), inner))),
    ];

    rows.extend(selectable_rows(&visible, cursor, inner));
    rows.extend(filler_rows(
        visible.len(),
        body,
        inner,
        list.is_empty()
            .then_some("no check runs yet in this window"),
    ));
    rows.push(box_row(&fit(
        "timeout = hit the time limit (exit 124, not a pass); stall = no CPU (137); gave up = no queue turn within wait-seconds (75)",
        inner,
    )));
    rows.push(box_row(&fit(&facts, inner)));
    rows.push(box_row(&fit(&advice, inner)));
    rows.push(footer_row(frame.message, LEGEND, inner));
    rows.push(box_bottom(
        frame.width,
        &format!(
            "{}, {stopped} of {total} runs stopped",
            plural(list.len(), "command")
        ),
        Color::Yellow,
    ));

    rows
}
