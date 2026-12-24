//! The usage view: every workspace's memory and CPU now, on average and at the most over the window (`src/perf-usage.ts`).

use ob_history::num::to_f64;
use ob_table::{Cell, Column, Kind, SortState, mark_cell, sort_rows, sort_title};
use ob_termtext::{Color, bold, box_bottom, box_row, box_top, dim, fit, inverse};
use serde::Deserialize;

use crate::fmt::{duration_ms, format_cpu, format_kb, pct, whole_percent};
use crate::text::{ago, head, pad_end, pad_start};

/// Rows of the frame besides the table: borders, header, three detail rows and the legend.
const CHROME: usize = 7;

/// A measure's average, 95th percentile and peak.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Stat {
    pub avg: f64,
    pub p95: f64,
    pub max: f64,
}

/// One workspace of `usage` in `perf.json`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct UsageRow {
    pub ws: String,
    pub samples: i64,
    #[serde(rename = "coveredMs", deserialize_with = "crate::whole::whole")]
    pub covered_ms: i64,
    #[serde(rename = "memKb")]
    pub mem_kb: Stat,
    pub cpu: Stat,
    #[serde(rename = "procsMax")]
    pub procs_max: i64,
    #[serde(rename = "lastAt", deserialize_with = "crate::whole::whole")]
    pub last_at: i64,
    #[serde(rename = "lastMemKb")]
    pub last_mem_kb: f64,
    #[serde(rename = "lastCpu")]
    pub last_cpu: f64,
    #[serde(rename = "lastProcs")]
    pub last_procs: i64,
}

/// One of Claude's usage limit windows, as far as the usage view reads it.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct LimitStats {
    pub pct: Stat,
    pub last: LimitLast,
    #[serde(rename = "burnPerHour")]
    pub burn_per_hour: Option<f64>,
}

/// The newest reading of a limit window.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct LimitLast {
    pub pct: f64,
}

/// The limits over a window; a window with no samples is absent.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct LimitsView {
    #[serde(rename = "fiveHour")]
    pub five_hour: Option<LimitStats>,
    pub weekly: Option<LimitStats>,
}

impl LimitsView {
    /// Whether the view has anything to show.
    #[must_use]
    pub const fn has_limits(&self) -> bool {
        self.five_hour.is_some() || self.weekly.is_some()
    }
}

const fn float(value: f64) -> Cell {
    Cell::Float(value)
}

/// The usage view's columns: what the header cells are and how each sorts.
pub const USAGE_COLUMNS: [Column<UsageRow>; 9] = [
    Column {
        id: "ws",
        label: "workspace",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.ws.clone())),
    },
    Column {
        id: "mem",
        label: "mem",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(float(row.last_mem_kb)),
    },
    Column {
        id: "memavg",
        label: "avg",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(float(row.mem_kb.avg)),
    },
    Column {
        id: "memp95",
        label: "p95",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(float(row.mem_kb.p95)),
    },
    Column {
        id: "memmax",
        label: "max",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(float(row.mem_kb.max)),
    },
    Column {
        id: "cpu",
        label: "cpu",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(float(row.last_cpu)),
    },
    Column {
        id: "cpuavg",
        label: "avg",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(float(row.cpu.avg)),
    },
    Column {
        id: "cpumax",
        label: "max",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(float(row.cpu.max)),
    },
    Column {
        id: "procs",
        label: "procs",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(Cell::Number(row.last_procs)),
    },
];

/// The columns `s` steps through, in order.
pub const USAGE_PRESETS: [&str; 6] = ["mem", "cpu", "memavg", "memmax", "cpuavg", "ws"];

/// The sort the view starts in: most memory now first, as `top` does.
pub const USAGE_DEFAULT: SortState = SortState {
    column: "mem",
    desc: true,
};

/// The rows ordered by `sort` (the default when there is none); equal rows keep the order they come in.
#[must_use]
pub fn list_usage(rows: &[UsageRow], sort: Option<SortState>) -> Vec<UsageRow> {
    sort_rows(rows, &USAGE_COLUMNS, sort.or(Some(USAGE_DEFAULT)))
}

fn mem(kb: f64) -> String {
    pad_start(&format_kb(kb), 6)
}

fn cpu_cell(percent: f64) -> String {
    pad_start(&format_cpu(percent), 5)
}

/// One table row: the workspace, then memory now / avg / p95 / max, CPU now / avg / max, and processes now.
fn usage_line(row: &UsageRow) -> String {
    format!(
        "{} {} {} {} {}  {} {} {}  {}",
        pad_end(&head(&row.ws, 26), 26),
        mem(row.last_mem_kb),
        mem(row.mem_kb.avg),
        mem(row.mem_kb.p95),
        mem(row.mem_kb.max),
        cpu_cell(row.last_cpu),
        cpu_cell(row.cpu.avg),
        cpu_cell(row.cpu.max),
        pad_start(&row.last_procs.to_string(), 5),
    )
}

/// Where the usage view sits on screen and what it shows besides the rows.
#[derive(Debug, Clone)]
pub struct UsageFrame<'a> {
    pub selected: usize,
    pub offset: usize,
    pub height: usize,
    pub width: usize,
    pub window_label: &'a str,
    pub window_ms: Option<i64>,
    pub sort: Option<SortState>,
    pub message: &'a str,
    /// Epoch ms the ages are counted from.
    pub now: i64,
    pub limits: Option<&'a LimitsView>,
}

/// One line for the detail row: each window's percent now, peak and burn.
fn limit_summary(view: Option<&LimitsView>) -> String {
    let Some(view) = view.filter(|view| view.has_limits()) else {
        return String::new();
    };
    let part = |name: &str, stats: Option<&LimitStats>| {
        stats.map_or_else(
            || format!("{name} –"),
            |stats| {
                let burn = stats.burn_per_hour.map_or_else(String::new, |burn| {
                    format!(", {}%/h", ob_history::num::to_fixed(burn, 1))
                });

                format!(
                    "{name} {} (peak {}{burn})",
                    whole_percent(stats.last.pct),
                    whole_percent(stats.pct.max)
                )
            },
        )
    };

    format!(
        "limits  {}; {}",
        part("session", view.five_hour.as_ref()),
        part("weekly", view.weekly.as_ref())
    )
}

const LEGEND: &str = "j/k move   g/G ends   </> column   v view   s order   S asc/desc   r reload   q quit   w window";

fn detail(row: Option<&UsageRow>, frame: &UsageFrame<'_>) -> [String; 2] {
    let Some(row) = row else {
        return [String::new(), String::new()];
    };
    let share = frame.window_ms.map_or_else(String::new, |window| {
        format!(
            "({} of the window) ",
            pct(to_f64(row.covered_ms), to_f64(window))
        )
    });

    [
        format!(
            "memory  p95 {}, max {}; CPU p95 {}, max {}; up to {} processes",
            format_kb(row.mem_kb.p95),
            format_kb(row.mem_kb.max),
            format_cpu(row.cpu.p95),
            format_cpu(row.cpu.max),
            row.procs_max,
        ),
        format!(
            "seen    {} samples covering {} {share}, last {} ago",
            row.samples,
            duration_ms(row.covered_ms),
            ago(frame.now.saturating_sub(row.last_at)),
        ),
    ]
}

/// The usage view as screen rows; the selected row's coverage and p95 show below.
#[must_use]
pub fn render_usage(list: &[UsageRow], frame: &UsageFrame<'_>) -> Vec<String> {
    let sort = frame.sort;
    let inner = frame.width.saturating_sub(4);
    let body = frame.height.saturating_sub(CHROME).max(1);
    let mark = |label: &str, padded: String, id: &str, right: bool| {
        mark_cell(&padded, label, sort, id, right)
    };
    let header = format!(
        "{} {} {} {} {}  {} {} {}  {}",
        mark("workspace", pad_end("workspace", 26), "ws", false),
        mark("mem", pad_start("mem", 6), "mem", true),
        mark("avg", pad_start("avg", 6), "memavg", true),
        mark("p95", pad_start("p95", 6), "memp95", true),
        mark("max", pad_start("max", 6), "memmax", true),
        mark("cpu", pad_start("cpu", 5), "cpu", true),
        mark("avg", pad_start("avg", 5), "cpuavg", true),
        mark("max", pad_start("max", 5), "cpumax", true),
        mark("procs", pad_start("procs", 5), "procs", true),
    );
    let title = sort_title(sort, &USAGE_COLUMNS);
    let title = if title.is_empty() {
        "default order"
    } else {
        &title
    };
    let mut rows = vec![
        box_top(
            &format!("Usage · {} · {title}", frame.window_label),
            frame.width,
        ),
        box_row(&dim(&fit(&header, inner))),
    ];
    let visible: Vec<&UsageRow> = list.iter().skip(frame.offset).take(body).collect();

    for (index, row) in visible.iter().enumerate() {
        let text = fit(&usage_line(row), inner);

        rows.push(box_row(
            &if frame.offset.saturating_add(index) == frame.selected {
                inverse(&text)
            } else {
                text
            },
        ));
    }

    for index in visible.len()..body {
        rows.push(box_row(&if list.is_empty() && index == 0 {
            dim(&fit(
                "no samples yet. The server records every perf.usage-interval-seconds",
                inner,
            ))
        } else {
            fit("", inner)
        }));
    }

    let [memory, seen] = detail(list.get(frame.selected), frame);

    rows.push(box_row(&fit(&memory, inner)));
    rows.push(box_row(&fit(&seen, inner)));
    rows.push(box_row(&fit(&limit_summary(frame.limits), inner)));
    rows.push(box_row(&if frame.message.is_empty() {
        dim(&fit(LEGEND, inner))
    } else {
        bold(&fit(frame.message, inner))
    }));
    rows.push(box_bottom(
        frame.width,
        &format!(
            "{} workspace{}",
            list.len(),
            if list.len() == 1 { "" } else { "s" }
        ),
        Color::Yellow,
    ));

    rows
}
