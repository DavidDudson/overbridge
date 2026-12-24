//! The machine view: the whole machine's CPU, memory, load and stalls as numbers and sparklines (`src/perf-usage.ts`).

use ob_history::num::{js_str, round_js, to_f64, to_fixed};
use ob_termtext::{Color, bold, box_bottom, box_row, box_top, dim, fit};
use serde::Deserialize;

use crate::fmt::{duration, format_kb, pct, whole_percent};
use crate::text::{ago, pad_end, pad_start};
use crate::usage::Stat;

const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

const NO_SAMPLES: &str =
    "no machine samples yet. The server records every perf.usage-interval-seconds";

const LEGEND: &str = "j/k move   g/G ends   v view   r reload   q quit   w window";

/// The newest machine sample, as far as the view reads it.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct MachineLast {
    #[serde(rename = "memTotalKb")]
    pub mem_total_kb: f64,
    #[serde(deserialize_with = "crate::whole::whole")]
    pub at: i64,
}

/// The machine over a window.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct MachineStats {
    pub samples: i64,
    #[serde(rename = "coveredMs")]
    pub covered_ms: f64,
    #[serde(rename = "pressureMs")]
    pub pressure_ms: f64,
    pub cpu: Option<Stat>,
    pub load1: Option<Stat>,
    #[serde(rename = "memUsedPercent")]
    pub mem_used_percent: Stat,
    #[serde(rename = "swapUsedPercent")]
    pub swap_used_percent: Stat,
    #[serde(rename = "memAvailMinKb")]
    pub mem_avail_min_kb: f64,
    pub last: MachineLast,
}

/// The machine over a window, with bucketed series (`None` where no sample falls) for the sparkline rows.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MachineView {
    pub stats: MachineStats,
    pub cpu: Vec<Option<f64>>,
    pub mem: Vec<Option<f64>>,
    pub load: Vec<Option<f64>>,
    pub stall: Vec<Option<f64>>,
}

/// Where the machine view sits on screen.
#[derive(Debug, Clone)]
pub struct MachineFrame<'a> {
    pub height: usize,
    pub width: usize,
    pub window_label: &'a str,
    pub message: &'a str,
    /// Epoch ms the ages are counted from.
    pub now: i64,
    /// The usage-limit lines to show under the summary, already formatted.
    pub limit_lines: &'a [String],
}

/// `values` as at most `cells` values: each the mean of its group's samples, `None` when the group has none.
fn downsample(values: &[Option<f64>], cells: usize) -> Vec<Option<f64>> {
    if values.len() <= cells {
        return values.to_vec();
    }

    (0..cells)
        .map(|index| {
            let from = index
                .saturating_mul(values.len())
                .checked_div(cells)
                .unwrap_or_default();
            let to = index
                .saturating_add(1)
                .saturating_mul(values.len())
                .checked_div(cells)
                .unwrap_or_default();
            let group: Vec<f64> = values
                .get(from..to)
                .unwrap_or_default()
                .iter()
                .flatten()
                .copied()
                .collect();

            (!group.is_empty()).then(|| group.iter().sum::<f64>() / to_f64(group.len()))
        })
        .collect()
}

/// A cell per value, scaled 0..`max`; a space where there was no sample. More values than `cells` are averaged in groups.
fn sparkline(values: &[Option<f64>], max: f64, cells: usize) -> String {
    let top = to_f64(BLOCKS.len().saturating_sub(1));
    let scale = if max == 0.0 { 1.0 } else { max };

    downsample(values, cells)
        .iter()
        .map(|value| {
            value.map_or(' ', |found| {
                let step = round_js(found / scale * top).clamp(0.0, top);

                BLOCKS
                    .iter()
                    .enumerate()
                    .find(|(index, _)| to_f64(*index) >= step)
                    .map_or('█', |(_, block)| *block)
            })
        })
        .collect()
}

fn stat_text(stat: Option<Stat>, show: impl Fn(f64) -> String) -> String {
    stat.map_or_else(
        || pad_end("no data", 28),
        |stat| {
            format!(
                "avg {}  p95 {}  max {}",
                pad_start(&show(stat.avg), 5),
                pad_start(&show(stat.p95), 5),
                pad_start(&show(stat.max), 5)
            )
        },
    )
}

fn load(value: f64) -> String {
    to_fixed(value, 1)
}

fn scale_of(values: &[Option<f64>]) -> f64 {
    values
        .iter()
        .flatten()
        .fold(1.0, |top, value| top.max(*value))
}

fn machine_lines(view: &MachineView, cells: usize, now: i64) -> Vec<String> {
    let stats = &view.stats;
    let line = |name: &str, text: &str, series: &[Option<f64>], max: f64| {
        format!(
            "{} {text}  {}",
            pad_end(name, 7),
            sparkline(series, max, cells)
        )
    };
    let stall_max = view
        .stall
        .iter()
        .flatten()
        .fold(0.0, |top: f64, value| top.max(*value));

    vec![
        line(
            "cpu",
            &stat_text(stats.cpu, whole_percent),
            &view.cpu,
            100.0,
        ),
        line(
            "memory",
            &stat_text(Some(stats.mem_used_percent), whole_percent),
            &view.mem,
            100.0,
        ),
        line(
            "load",
            &stat_text(stats.load1, load),
            &view.load,
            scale_of(&view.load),
        ),
        line(
            "stall",
            &pad_end(&format!("mem PSI max {}", whole_percent(stall_max)), 30),
            &view.stall,
            scale_of(&view.stall),
        ),
        String::new(),
        format!(
            "pressure {} under pressure ({} of covered time)",
            duration(stats.pressure_ms),
            pct(stats.pressure_ms, stats.covered_ms)
        ),
        format!(
            "swap     avg {}, max {} used",
            whole_percent(stats.swap_used_percent.avg),
            whole_percent(stats.swap_used_percent.max)
        ),
        format!(
            "memory   lowest available {} of {}",
            format_kb(stats.mem_avail_min_kb),
            format_kb(stats.last.mem_total_kb)
        ),
        format!(
            "covered  {} ({} samples), last {} ago",
            duration(stats.covered_ms),
            js_str(to_f64(stats.samples)),
            ago(now.saturating_sub(stats.last.at))
        ),
    ]
}

/// The machine view as screen rows; `view` is `None` before the first sample.
#[must_use]
pub fn render_machine(view: Option<&MachineView>, frame: &MachineFrame<'_>) -> Vec<String> {
    let inner = frame.width.saturating_sub(4);
    let body = frame.height.saturating_sub(4).max(1);
    let cells = inner.saturating_sub(46).clamp(10, 60);
    let mut lines = view.map_or_else(
        || vec![dim(NO_SAMPLES)],
        |view| machine_lines(view, cells, frame.now),
    );

    if !frame.limit_lines.is_empty() {
        lines.push(String::new());
        lines.extend(frame.limit_lines.iter().cloned());
    }

    let mut rows = vec![box_top(
        &format!("Machine · {}", frame.window_label),
        frame.width,
    )];

    rows.extend(
        (0..body).map(|index| box_row(&fit(lines.get(index).map_or("", String::as_str), inner))),
    );
    rows.push(box_row(&if frame.message.is_empty() {
        dim(&fit(LEGEND, inner))
    } else {
        bold(&fit(frame.message, inner))
    }));
    rows.push(box_bottom(frame.width, "whole machine", Color::Yellow));

    rows
}
