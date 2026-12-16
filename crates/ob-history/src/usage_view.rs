//! The text of `overbridge history --by usage|machine` (`src/perf-usage.ts`): the usage table, the machine summary and Claude's limits.
//!
//! The views are the JSON `series` builds (`usage_rows`, `machine_view`, `limits_view_at`); numbers print the way JavaScript prints them.

use serde_json::Value;

use crate::num::{js_str, round_js, to_fixed};
use crate::report::{ago, cut, duration, field, pad_end, pad_start, pct};
use crate::series::left_secs;

/// What the machine views say with no sample.
pub(crate) const NO_MACHINE_SAMPLES: &str =
    "no machine samples yet: the server records every perf.usage-interval-seconds";

const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const FIVE_HOUR_SECS: f64 = 5.0 * 3600.0;
const WEEK_SECS: f64 = 7.0 * 86_400.0;

/// `formatKb`: `1.2G`, `340M`, `12K` for a size in kB.
#[must_use]
pub(crate) fn format_kb(kb: f64) -> String {
    if kb >= 1024.0 * 1024.0 {
        return format!("{}G", to_fixed(kb / 1024.0 / 1024.0, 1));
    }
    if kb >= 1024.0 {
        return format!("{}M", js_str(round_js(kb / 1024.0)));
    }
    format!("{}K", js_str(round_js(kb)))
}

/// `formatCpu`: `12%` or `0.4%` for a CPU share.
#[must_use]
pub(crate) fn format_cpu(percent: f64) -> String {
    if percent >= 10.0 {
        format!("{}%", js_str(round_js(percent)))
    } else {
        format!("{}%", to_fixed(percent, 1))
    }
}

fn percent(total: f64) -> String {
    format!("{}%", js_str(round_js(total)))
}

fn load(total: f64) -> String {
    to_fixed(total, 1)
}

fn child<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&Value::Null)
}

/// One usage table row: the workspace, then memory now / avg / p95 / max, CPU now / avg / max, and processes now.
#[must_use]
pub(crate) fn usage_line(row: &Value) -> String {
    let mem = |kb: f64| pad_start(&format_kb(kb), 6);
    let cpu = |path: f64| pad_start(&format_cpu(path), 5);
    let (meta, ch) = (child(row, "memKb"), child(row, "cpu"));
    format!(
        "{} {} {} {} {}  {} {} {}  {}",
        pad_end(&cut(crate::report::text(row, "ws"), 26), 26),
        mem(field(row, "lastMemKb")),
        mem(field(meta, "avg")),
        mem(field(meta, "p95")),
        mem(field(meta, "max")),
        cpu(field(row, "lastCpu")),
        cpu(field(ch, "avg")),
        cpu(field(ch, "max")),
        pad_start(&js_str(field(row, "lastProcs")), 5),
    )
}

/// `--by usage` text: the table and, for every workspace, the limits summary; one line when no sample.
#[must_use]
pub(crate) fn usage_text(rows: &[Value], limits: &Value, every_workspace: bool) -> String {
    if rows.is_empty() {
        return "no usage samples yet".to_owned();
    }
    let header = format!(
        "{} {} {} {} {}  {} {} {}  {}",
        pad_end("workspace", 26),
        pad_start("mem", 6),
        pad_start("avg", 6),
        pad_start("p95", 6),
        pad_start("max", 6),
        pad_start("cpu", 5),
        pad_start("avg", 5),
        pad_start("max", 5),
        pad_start("procs", 5),
    );
    let mut lines = vec![header];
    lines.extend(rows.iter().map(usage_line));
    let summary = limit_summary(limits);
    if every_workspace && !summary.is_empty() {
        lines.push(String::new());
        lines.push(summary);
    }
    lines.join("\n")
}

fn downsample(values: &[Option<f64>], cells: usize) -> Vec<Option<f64>> {
    if values.len() <= cells {
        return values.to_vec();
    }
    (0..cells)
        .map(|index| {
            let (lo, hi) = (
                index * values.len() / cells,
                (index + 1) * values.len() / cells,
            );
            let group: Vec<f64> = values
                .get(lo..hi)
                .unwrap_or_default()
                .iter()
                .flatten()
                .copied()
                .collect();
            #[expect(
                clippy::cast_precision_loss,
                reason = "a group holds at most a few hundred samples"
            )]
            let count = group.len() as f64;
            if group.is_empty() {
                None
            } else {
                Some(group.iter().fold(0.0, |item, value| item + value) / count)
            }
        })
        .collect()
}

/// `sparkline`: a cell per value scaled 0..`max`, a space where there was no sample.
#[must_use]
pub(crate) fn sparkline(values: &[Option<f64>], max: f64, cells: usize) -> String {
    let scale = if max == 0.0 { 1.0 } else { max };
    downsample(values, cells)
        .into_iter()
        .map(|value| {
            value.map_or(' ', |value| {
                let at = round_js(value / scale * (7.0)).clamp(0.0, 7.0);
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "clamped to 0..=7"
                )]
                let idx = at as usize;
                BLOCKS.get(idx).copied().unwrap_or(' ')
            })
        })
        .collect()
}

fn cells_of(value: &Value) -> Vec<Option<f64>> {
    value
        .as_array()
        .map_or_else(Vec::new, |first| first.iter().map(Value::as_f64).collect())
}

fn scale_of(values: &[Option<f64>]) -> f64 {
    values
        .iter()
        .fold(1.0, |meta, value| meta.max(value.unwrap_or(0.0)))
}

fn stat_text(string: Option<&Value>, file: fn(f64) -> String) -> String {
    string.filter(|string| !string.is_null()).map_or_else(
        || pad_end("no data", 28),
        |string| {
            format!(
                "avg {}  p95 {}  max {}",
                pad_start(&file(field(string, "avg")), 5),
                pad_start(&file(field(string, "p95")), 5),
                pad_start(&file(field(string, "max")), 5),
            )
        },
    )
}

/// Whether the limits view has either window.
#[must_use]
pub(crate) fn has_limits(limits: &Value) -> bool {
    ["fiveHour", "weekly"]
        .iter()
        .any(|kind| limits.get(kind).is_some_and(|value| !value.is_null()))
}

/// `timeLeft`: `2h10m` or `3d4h`.
fn time_left(secs: f64) -> String {
    let string = secs.max(0.0).floor();
    if string >= 86_400.0 {
        format!(
            "{}d{}h",
            js_str((string / 86_400.0).floor()),
            js_str(((string % 86_400.0) / 3600.0).floor())
        )
    } else {
        format!(
            "{}h{}m",
            js_str((string / 3600.0).floor()),
            js_str(((string % 3600.0) / 60.0).floor())
        )
    }
}

fn working_time_text(secs: f64) -> String {
    let string = secs.max(0.0).floor();
    format!(
        "{}h{}m",
        js_str((string / 3600.0).floor()),
        js_str(((string % 3600.0) / 60.0).floor())
    )
}

/// One limit window's names and lengths, in the order the views list them.
const WINDOWS: [(&str, &str, f64); 2] = [
    ("fiveHour", "session", FIVE_HOUR_SECS),
    ("weekly", "weekly", WEEK_SECS),
];

/// The working hours that apply to a window: only the weekly one counts them.
fn hours_for<'a>(key: &str, limits: &'a Value) -> Option<&'a Value> {
    if key == "weekly" {
        limits.get("workingHours").filter(|value| !value.is_null())
    } else {
        None
    }
}

fn span_text(secs: f64, hours: Option<&Value>) -> String {
    if hours.is_some() {
        format!("{} working", working_time_text(secs))
    } else {
        time_left(secs)
    }
}

fn burn_text(string: &Value, hours: Option<&Value>) -> String {
    let Some(burn) = string.get("burnPerHour").and_then(Value::as_f64) else {
        return if string.get("hitsLimit").and_then(Value::as_bool) == Some(true) {
            "limit reached".to_owned()
        } else {
            "burn unknown this early in the window".to_owned()
        };
    };
    let last = child(string, "last");
    let reach = match string.get("hoursToLimit").and_then(Value::as_f64) {
        None => String::new(),
        Some(0.0) => ", limit reached".to_owned(),
        Some(head) => format!(
            ", limit in {}{}",
            span_text(head * 3600.0, hours),
            if string.get("hitsLimit").and_then(Value::as_bool) == Some(true) {
                " (before the reset)"
            } else {
                ""
            }
        ),
    };
    let projected = string
        .get("projectedPct")
        .and_then(Value::as_f64)
        .unwrap_or_else(|| field(last, "pct"));
    format!(
        "burn {}%/h, {} at the reset{reach}",
        to_fixed(burn, 1),
        percent(projected)
    )
}

/// Claude's usage limits as plain lines: per window the percent used (average, p95, peak) with a sparkline, then where it stands.
#[must_use]
pub(crate) fn limit_lines(limits: &Value, cells: usize, now: f64, offset_min: f64) -> Vec<String> {
    let mut out = Vec::new();
    for (key, name, window_secs) in WINDOWS {
        let Some(string) = limits.get(key).filter(|value| !value.is_null()) else {
            continue;
        };
        let hours = hours_for(key, limits);
        let last = child(string, "last");
        let resets_at = field(last, "resetsAt");
        let reset = if resets_at * 1000.0 > now {
            let left = hours.map_or_else(
                || time_left(resets_at - now / 1000.0),
                |_| {
                    working_time_text(left_secs(
                        resets_at,
                        window_secs,
                        now / 1000.0,
                        hours,
                        offset_min,
                    ))
                },
            );
            format!(
                "resets in {left}{}",
                if hours.is_some() { " working" } else { "" }
            )
        } else {
            "reset since".to_owned()
        };
        let series = cells_of(child(
            limits,
            if key == "fiveHour" {
                "fiveHourSeries"
            } else {
                "weeklySeries"
            },
        ));
        out.push(format!(
            "{} {}  {}",
            pad_end(name, 7),
            stat_text(string.get("pct"), percent),
            sparkline(&series, 100.0, cells)
        ));
        let windows = field(string, "windows");
        out.push(format!(
            "        now {} ({} ago), {reset}, {}; {} window{}, {} samples",
            percent(field(last, "pct")),
            ago(now - field(last, "at")),
            burn_text(string, hours),
            js_str(windows),
            if (windows - 1.0).abs() < f64::EPSILON {
                ""
            } else {
                "s"
            },
            js_str(field(string, "samples")),
        ));
    }
    out
}

/// One line for the usage view's detail row: each window's percent now, peak and burn.
#[must_use]
pub(crate) fn limit_summary(limits: &Value) -> String {
    if !has_limits(limits) {
        return String::new();
    }
    let parts: Vec<String> = WINDOWS
        .iter()
        .map(|(key, name, _)| {
            limits
                .get(key)
                .filter(|value| !value.is_null())
                .map_or_else(
                    || format!("{name} –"),
                    |string| {
                        let burn = string
                            .get("burnPerHour")
                            .and_then(Value::as_f64)
                            .map_or_else(String::new, |second| {
                                format!(", {}%/h", to_fixed(second, 1))
                            });
                        format!(
                            "{name} {} (peak {}{burn})",
                            percent(field(child(string, "last"), "pct")),
                            percent(field(child(string, "pct"), "max"))
                        )
                    },
                )
        })
        .collect();
    format!("limits  {}", parts.join("; "))
}

/// The machine summary as plain lines: one per measure with its numbers and a sparkline `cells` wide, then the time under pressure and coverage.
#[must_use]
pub(crate) fn machine_lines(
    view: &Value,
    cells: usize,
    now: f64,
    limits: &Value,
    offset_min: f64,
) -> Vec<String> {
    let string = child(view, "stats");
    let line = |name: &str, text: &str, series: &[Option<f64>], max: f64| {
        format!(
            "{} {text}  {}",
            pad_end(name, 7),
            sparkline(series, max, cells)
        )
    };
    let (cpu, mem, load_s, stall) = (
        cells_of(child(view, "cpu")),
        cells_of(child(view, "mem")),
        cells_of(child(view, "load")),
        cells_of(child(view, "stall")),
    );
    let stall_max = stall
        .iter()
        .fold(0.0_f64, |meta, value| meta.max(value.unwrap_or(0.0)));
    let last = child(string, "last");
    let mut out = vec![
        line("cpu", &stat_text(string.get("cpu"), percent), &cpu, 100.0),
        line(
            "memory",
            &stat_text(string.get("memUsedPercent"), percent),
            &mem,
            100.0,
        ),
        line(
            "load",
            &stat_text(string.get("load1"), load),
            &load_s,
            scale_of(&load_s),
        ),
        line(
            "stall",
            &pad_end(&format!("mem PSI max {}", percent(stall_max)), 30),
            &stall,
            scale_of(&stall),
        ),
        String::new(),
        format!(
            "pressure {} under pressure ({} of covered time)",
            duration(field(string, "pressureMs")),
            pct(field(string, "pressureMs"), field(string, "coveredMs"))
        ),
        format!(
            "swap     avg {}, max {} used",
            percent(field(child(string, "swapUsedPercent"), "avg")),
            percent(field(child(string, "swapUsedPercent"), "max"))
        ),
        format!(
            "memory   lowest available {} of {}",
            format_kb(field(string, "memAvailMinKb")),
            format_kb(field(last, "memTotalKb"))
        ),
        format!(
            "covered  {} ({} samples), last {} ago",
            duration(field(string, "coveredMs")),
            js_str(field(string, "samples")),
            ago(now - field(last, "at"))
        ),
    ];
    if has_limits(limits) {
        out.push(String::new());
        out.extend(limit_lines(limits, cells, now, offset_min));
    }
    out
}
