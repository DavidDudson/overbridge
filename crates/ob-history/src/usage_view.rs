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

fn percent(n: f64) -> String {
    format!("{}%", js_str(round_js(n)))
}

fn load(n: f64) -> String {
    to_fixed(n, 1)
}

fn child<'a>(v: &'a Value, key: &str) -> &'a Value {
    v.get(key).unwrap_or(&Value::Null)
}

/// One usage table row: the workspace, then memory now / avg / p95 / max, CPU now / avg / max, and processes now.
#[must_use]
pub(crate) fn usage_line(r: &Value) -> String {
    let mem = |kb: f64| pad_start(&format_kb(kb), 6);
    let cpu = |p: f64| pad_start(&format_cpu(p), 5);
    let (m, c) = (child(r, "memKb"), child(r, "cpu"));
    format!(
        "{} {} {} {} {}  {} {} {}  {}",
        pad_end(&cut(crate::report::text(r, "ws"), 26), 26),
        mem(field(r, "lastMemKb")),
        mem(field(m, "avg")),
        mem(field(m, "p95")),
        mem(field(m, "max")),
        cpu(field(r, "lastCpu")),
        cpu(field(c, "avg")),
        cpu(field(c, "max")),
        pad_start(&js_str(field(r, "lastProcs")), 5),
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
        .map(|i| {
            let (lo, hi) = (i * values.len() / cells, (i + 1) * values.len() / cells);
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
                Some(group.iter().fold(0.0, |t, v| t + v) / count)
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
        .map(|v| {
            v.map_or(' ', |v| {
                let at = round_js(v / scale * (7.0)).clamp(0.0, 7.0);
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

fn cells_of(v: &Value) -> Vec<Option<f64>> {
    v.as_array()
        .map_or_else(Vec::new, |a| a.iter().map(Value::as_f64).collect())
}

fn scale_of(values: &[Option<f64>]) -> f64 {
    values.iter().fold(1.0, |m, v| m.max(v.unwrap_or(0.0)))
}

fn stat_text(s: Option<&Value>, f: fn(f64) -> String) -> String {
    s.filter(|s| !s.is_null()).map_or_else(
        || pad_end("no data", 28),
        |s| {
            format!(
                "avg {}  p95 {}  max {}",
                pad_start(&f(field(s, "avg")), 5),
                pad_start(&f(field(s, "p95")), 5),
                pad_start(&f(field(s, "max")), 5),
            )
        },
    )
}

/// Whether the limits view has either window.
#[must_use]
pub(crate) fn has_limits(limits: &Value) -> bool {
    ["fiveHour", "weekly"]
        .iter()
        .any(|k| limits.get(k).is_some_and(|v| !v.is_null()))
}

/// `timeLeft`: `2h10m` or `3d4h`.
fn time_left(secs: f64) -> String {
    let s = secs.max(0.0).floor();
    if s >= 86_400.0 {
        format!(
            "{}d{}h",
            js_str((s / 86_400.0).floor()),
            js_str(((s % 86_400.0) / 3600.0).floor())
        )
    } else {
        format!(
            "{}h{}m",
            js_str((s / 3600.0).floor()),
            js_str(((s % 3600.0) / 60.0).floor())
        )
    }
}

fn working_time_text(secs: f64) -> String {
    let s = secs.max(0.0).floor();
    format!(
        "{}h{}m",
        js_str((s / 3600.0).floor()),
        js_str(((s % 3600.0) / 60.0).floor())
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
        limits.get("workingHours").filter(|v| !v.is_null())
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

fn burn_text(s: &Value, hours: Option<&Value>) -> String {
    let Some(burn) = s.get("burnPerHour").and_then(Value::as_f64) else {
        return if s.get("hitsLimit").and_then(Value::as_bool) == Some(true) {
            "limit reached".to_owned()
        } else {
            "burn unknown this early in the window".to_owned()
        };
    };
    let last = child(s, "last");
    let reach = match s.get("hoursToLimit").and_then(Value::as_f64) {
        None => String::new(),
        Some(0.0) => ", limit reached".to_owned(),
        Some(h) => format!(
            ", limit in {}{}",
            span_text(h * 3600.0, hours),
            if s.get("hitsLimit").and_then(Value::as_bool) == Some(true) {
                " (before the reset)"
            } else {
                ""
            }
        ),
    };
    let projected = s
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
        let Some(s) = limits.get(key).filter(|v| !v.is_null()) else {
            continue;
        };
        let hours = hours_for(key, limits);
        let last = child(s, "last");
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
            stat_text(s.get("pct"), percent),
            sparkline(&series, 100.0, cells)
        ));
        let windows = field(s, "windows");
        out.push(format!(
            "        now {} ({} ago), {reset}, {}; {} window{}, {} samples",
            percent(field(last, "pct")),
            ago(now - field(last, "at")),
            burn_text(s, hours),
            js_str(windows),
            if (windows - 1.0).abs() < f64::EPSILON {
                ""
            } else {
                "s"
            },
            js_str(field(s, "samples")),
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
        .map(
            |(key, name, _)| match limits.get(key).filter(|v| !v.is_null()) {
                Some(s) => {
                    let burn = s
                        .get("burnPerHour")
                        .and_then(Value::as_f64)
                        .map_or_else(String::new, |b| format!(", {}%/h", to_fixed(b, 1)));
                    format!(
                        "{name} {} (peak {}{burn})",
                        percent(field(child(s, "last"), "pct")),
                        percent(field(child(s, "pct"), "max"))
                    )
                }
                None => format!("{name} –"),
            },
        )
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
    let s = child(view, "stats");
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
    let stall_max = stall.iter().fold(0.0_f64, |m, v| m.max(v.unwrap_or(0.0)));
    let last = child(s, "last");
    let mut out = vec![
        line("cpu", &stat_text(s.get("cpu"), percent), &cpu, 100.0),
        line(
            "memory",
            &stat_text(s.get("memUsedPercent"), percent),
            &mem,
            100.0,
        ),
        line(
            "load",
            &stat_text(s.get("load1"), load),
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
            duration(field(s, "pressureMs")),
            pct(field(s, "pressureMs"), field(s, "coveredMs"))
        ),
        format!(
            "swap     avg {}, max {} used",
            percent(field(child(s, "swapUsedPercent"), "avg")),
            percent(field(child(s, "swapUsedPercent"), "max"))
        ),
        format!(
            "memory   lowest available {} of {}",
            format_kb(field(s, "memAvailMinKb")),
            format_kb(field(last, "memTotalKb"))
        ),
        format!(
            "covered  {} ({} samples), last {} ago",
            duration(field(s, "coveredMs")),
            js_str(field(s, "samples")),
            ago(now - field(last, "at"))
        ),
    ];
    if has_limits(limits) {
        out.push(String::new());
        out.extend(limit_lines(limits, cells, now, offset_min));
    }
    out
}
