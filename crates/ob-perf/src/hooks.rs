//! The hooks view: how long each overbridge hook process takes, per hook and event (`src/perf-hooks.ts`).

use ob_history::hooks::{MissingPre, ms_text};
use ob_table::{Cell, Column, Kind, SortState, mark_cell, sort_rows, sort_title};
use ob_termtext::{Color, box_bottom, box_row, box_top, dim, fit, plural};
use serde::Deserialize;

use crate::frame::{ListCursor, VIEW_CHROME, ViewFrame, filler_rows, footer_row, selectable_rows};
use crate::text::{pad_end, pad_start};

const LEGEND: &str = "j/k move   g/G ends   </> column   v view   s order   S asc/desc   r reload   q quit   w window";

/// One hook and event of the window, folded from the hook timing records.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HookRow {
    pub hook: String,
    pub event: String,
    #[serde(rename = "impl")]
    pub implementation: String,
    pub runs: i64,
    pub p50: f64,
    pub p95: f64,
    pub max: f64,
    #[serde(rename = "bootP95")]
    pub boot_p95: f64,
    pub blocked: i64,
    pub errors: i64,
    #[serde(rename = "worstStage")]
    pub worst_stage: String,
}

/// One of the slowest runs.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HookOffender {
    pub ws: String,
    pub hook: String,
    #[serde(rename = "impl")]
    pub implementation: String,
    pub event: String,
    pub tool: Option<String>,
    pub ms: f64,
    pub stage: String,
    #[serde(rename = "stageMs")]
    pub stage_ms: f64,
}

/// What the hooks view shows besides its rows.
#[derive(Debug, Clone, Copy)]
pub struct HookExtras<'a> {
    pub offenders: &'a [HookOffender],
    pub missing: MissingPre,
}

const fn count(value: i64) -> Cell {
    Cell::Number(value)
}

const fn ms(value: f64) -> Cell {
    Cell::Float(value)
}

/// The hooks view's columns: what the header cells are and how each sorts.
pub const HOOK_COLUMNS: [Column<HookRow>; 10] = [
    Column {
        id: "hook",
        label: "hook",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.hook.clone())),
    },
    Column {
        id: "event",
        label: "event",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.event.clone())),
    },
    Column {
        id: "impl",
        label: "impl",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.implementation.clone())),
    },
    Column {
        id: "runs",
        label: "runs",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(count(row.runs)),
    },
    Column {
        id: "p50",
        label: "p50",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(ms(row.p50)),
    },
    Column {
        id: "p95",
        label: "p95",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(ms(row.p95)),
    },
    Column {
        id: "max",
        label: "max",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(ms(row.max)),
    },
    Column {
        id: "boot",
        label: "boot p95",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(ms(row.boot_p95)),
    },
    Column {
        id: "block",
        label: "block",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(count(row.blocked)),
    },
    Column {
        id: "error",
        label: "error",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(count(row.errors)),
    },
];

/// The columns `s` steps through, in order.
pub const HOOK_PRESETS: [&str; 4] = ["p95", "max", "runs", "boot"];

/// The sort the view starts in: the slowest p95 first.
pub const HOOK_DEFAULT: SortState = SortState {
    column: "p95",
    desc: true,
};

/// The rows ordered by `sort` (the default when there is none); equal rows keep the slowest-first order they come in.
#[must_use]
pub fn list_hooks(rows: &[HookRow], sort: Option<SortState>) -> Vec<HookRow> {
    sort_rows(rows, &HOOK_COLUMNS, sort.or(Some(HOOK_DEFAULT)))
}

const fn event_of(event: &str) -> &str {
    if event.is_empty() { "?" } else { event }
}

fn table_line(row: &HookRow) -> String {
    format!(
        "{} {} {} {} {} {} {} {} {} {}",
        pad_end(&row.hook, 10),
        pad_end(event_of(&row.event), 18),
        pad_end(&row.implementation, 4),
        pad_start(&row.runs.to_string(), 6),
        pad_start(&ms_text(row.p50), 7),
        pad_start(&ms_text(row.p95), 7),
        pad_start(&ms_text(row.max), 7),
        pad_start(&ms_text(row.boot_p95), 9),
        pad_start(&row.blocked.to_string(), 6),
        pad_start(&row.errors.to_string(), 6),
    )
}

fn header_line(sort: Option<SortState>) -> String {
    let mark = |label: &str, padded: String, id: &str| mark_cell(&padded, label, sort, id, false);

    format!(
        "{} {} {} {} {} {} {} {} {} {}",
        mark("hook", pad_end("hook", 10), "hook"),
        mark("event", pad_end("event", 18), "event"),
        mark("impl", pad_end("impl", 4), "impl"),
        mark("runs", pad_start("runs", 6), "runs"),
        mark("p50", pad_start("p50", 7), "p50"),
        mark("p95", pad_start("p95", 7), "p95"),
        mark("max", pad_start("max", 7), "max"),
        mark("boot p95", pad_start("boot p95", 9), "boot"),
        mark("block", pad_start("block", 6), "block"),
        mark("error", pad_start("error", 6), "error"),
    )
}

/// The selected row's dominant stage, the slowest run, and the calls with no recorded start.
fn detail(extras: &HookExtras<'_>, row: Option<&HookRow>) -> [String; 3] {
    let stage = row.map_or_else(String::new, |row| {
        format!(
            "stage   the slowest {} {} run spent most of its time in {}",
            row.hook,
            event_of(&row.event),
            row.worst_stage
        )
    });
    let slowest = extras.offenders.first().map_or_else(String::new, |worst| {
        let tool = worst
            .tool
            .as_deref()
            .filter(|tool| !tool.is_empty())
            .map_or_else(String::new, |tool| format!(" {tool}"));

        format!(
            "slowest {} {} {} {}{tool} in {}: {} {}",
            ms_text(worst.ms),
            worst.hook,
            worst.implementation,
            event_of(&worst.event),
            worst.ws,
            worst.stage,
            ms_text(worst.stage_ms)
        )
    });
    let missing = if extras.missing.calls == 0 {
        String::new()
    } else {
        format!(
            "no PreToolUse recorded for {} of {} tool calls (a hook killed at its timeout, or one that never started)",
            extras.missing.missing, extras.missing.calls
        )
    };

    [stage, slowest, missing]
}

/// The hooks view as screen rows; the selected row's dominant stage, the slowest runs and the calls with no recorded start show below.
#[must_use]
pub fn render_hooks(
    extras: &HookExtras<'_>,
    list: &[HookRow],
    cursor: ListCursor,
    frame: &ViewFrame<'_>,
) -> Vec<String> {
    let sort = frame.sort;
    let inner = frame.width.saturating_sub(4);
    let body = frame.height.saturating_sub(VIEW_CHROME).max(1);
    let title = sort_title(sort, &HOOK_COLUMNS);
    let title = if title.is_empty() {
        "default order"
    } else {
        &title
    };
    let visible: Vec<String> = list
        .iter()
        .skip(cursor.offset)
        .take(body)
        .map(table_line)
        .collect();
    let runs: i64 = list.iter().map(|row| row.runs).sum();
    let mut rows = vec![
        box_top(
            &format!("Hook latency · {} · {title}", frame.window_label),
            frame.width,
        ),
        box_row(&dim(&fit(&header_line(sort), inner))),
    ];

    rows.extend(selectable_rows(&visible, cursor, inner));
    rows.extend(filler_rows(
        visible.len(),
        body,
        inner,
        list.is_empty().then_some(
            "no hook runs yet: every guard, hook and agent-gate run is timed as the agent makes tool calls",
        ),
    ));
    rows.extend(
        detail(extras, list.get(cursor.selected))
            .iter()
            .map(|line| box_row(&fit(line, inner))),
    );
    rows.push(footer_row(frame.message, LEGEND, inner));
    rows.push(box_bottom(
        frame.width,
        &format!("{}, {runs} runs", plural(list.len(), "hook event")),
        Color::Yellow,
    ));

    rows
}
