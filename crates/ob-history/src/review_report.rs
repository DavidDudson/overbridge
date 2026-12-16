//! `overbridge history --by reviews`: what each mob-review reviewer found over the window.
//!
//! This is `statsReport` of `src/review-metrics.ts`
//! and `reviewStats` of `src/review-stats.ts`), over the panels `reviews::panels_since` enriches.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::num::{js_str, num, round_js, to_fixed};
use crate::report::{field, pad_end, pad_start};
use crate::repos::locale_compare;

/// A reviewer needs this many runs before it is called useless.
const NEVER_MIN_RUNS: f64 = 5.0;

/// The outcomes of findings the aggregate dropped.
const DROPPED: [&str; 3] = ["duplicate", "copilot-duplicate", "style-dropped"];

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// `changeRequested + nit + future` of the counts at `key`.
fn counts(value: &Value, key: &str) -> (f64, f64, f64) {
    let ch = value.get(key).unwrap_or(&Value::Null);
    (
        field(ch, "changeRequested"),
        field(ch, "nit"),
        field(ch, "future"),
    )
}

fn total((first, second, ch): (f64, f64, f64)) -> f64 {
    first + second + ch
}

/// A panel that actually reviewed the tree: a reused mark or a skipped run says nothing about the reviewers.
fn ran_panel(record: &Value) -> bool {
    !matches!(text(record, "status"), Some("mark-reused" | "skipped"))
}

/// The newest record per reviewed tree (a rerun replaces the earlier aggregate) among the panels that ran, oldest key first.
fn latest(panels: &[(String, Value)]) -> Vec<&Value> {
    let mut kept: Vec<&Value> = panels
        .iter()
        .map(|path| &path.1)
        .filter(|row| ran_panel(row))
        .collect();
    kept.sort_by(|first, second| field(first, "at").total_cmp(&field(second, "at")));
    let mut position: HashMap<String, usize> = HashMap::new();
    let mut slots: Vec<&Value> = Vec::new();
    for (idx, row) in kept.into_iter().enumerate() {
        let key = text(row, "tree")
            .filter(|item| !item.is_empty())
            .map_or_else(
                || format!("#{idx}"),
                |tree| format!("{}:{tree}", text(row, "repo").unwrap_or("")),
            );
        if let Some(path) = position.get(&key) {
            if let Some(slot) = slots.get_mut(*path) {
                *slot = row;
            }
        } else {
            position.insert(key, slots.len());
            slots.push(row);
        }
    }
    slots
}

#[derive(Default)]
struct Acc {
    runs: f64,
    failed: f64,
    skipped: f64,
    durations: Vec<f64>,
    found: (f64, f64, f64),
    hits: f64,
    kept: f64,
    outcomes: Vec<String>,
    cost: Option<f64>,
}

fn add_tally(first: &mut Acc, item: &Value) {
    let status = text(item, "status");
    if matches!(status, Some("failed" | "timed-out")) {
        first.failed += 1.0;
        return;
    }
    if status == Some("skipped") || item.get("inScope").and_then(Value::as_bool) != Some(true) {
        first.skipped += 1.0;
        return;
    }
    first.runs += 1.0;
    let found = counts(item, "found");
    first.found = (
        first.found.0 + found.0,
        first.found.1 + found.1,
        first.found.2 + found.2,
    );
    first.kept += total(counts(item, "kept"));
    if total(found) > 0.0 {
        first.hits += 1.0;
    }
    if let Some(ms) = item.get("ms").and_then(Value::as_f64) {
        first.durations.push(ms);
    }
    if let Some(cost) = item.get("costUsd").and_then(Value::as_f64) {
        first.cost = Some(first.cost.unwrap_or(0.0) + cost);
    }
    for file in items(item, "findings") {
        first
            .outcomes
            .push(text(file, "outcome").unwrap_or_default().to_owned());
    }
}

/// Nearest-rank percentile of `values` (any order); none with none.
fn percentile(values: &[f64], path: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a run count is small and the rank is clamped into the list"
    )]
    let rank = ((path / 100.0 * sorted.len() as f64).ceil() - 1.0).max(0.0) as usize;
    sorted.get(rank.min(sorted.len() - 1)).copied()
}

struct Metrics {
    name: String,
    runs: f64,
    failed: f64,
    skipped: f64,
    skipped_rate: f64,
    total_ms: f64,
    found: (f64, f64, f64),
    found_total: f64,
    per_run: f64,
    hit_rate: f64,
    kept: f64,
    useful: f64,
    median: Option<f64>,
    p95: Option<f64>,
    fixed_rate: Option<f64>,
    duplicate_rate: Option<f64>,
    useful_per_min: Option<f64>,
    cost: Option<f64>,
    useful_per_usd: Option<f64>,
    verdict: Option<&'static str>,
}

/// `part / whole`, zero when there is no whole.
fn ratio(part: f64, whole: f64) -> f64 {
    if whole > 0.0 { part / whole } else { 0.0 }
}

/// A reviewer that has run enough but found nothing, or found only what was dropped as a duplicate.
fn verdict_of(first: &Acc, found_total: f64) -> Option<&'static str> {
    if first.runs < NEVER_MIN_RUNS {
        return None;
    }
    if found_total == 0.0 {
        return Some("never-finds");
    }
    let only_duplicates = !first.outcomes.is_empty()
        && first
            .outcomes
            .iter()
            .all(|opts| DROPPED.contains(&opts.as_str()));
    only_duplicates.then_some("only-duplicates")
}

fn metrics(name: &str, first: &Acc) -> Metrics {
    let known = first.outcomes.len();
    let count = |keep: &dyn Fn(&str) -> bool| -> f64 {
        first
            .outcomes
            .iter()
            .filter(|opts| keep(opts))
            .fold(0.0, |size, _| size + 1.0)
    };
    let dropped_n = count(&|opts| DROPPED.contains(&opts));
    let fixed = count(&|opts| opts == "fixed");
    let useful = if known > 0 {
        count(&|opts| !DROPPED.contains(&opts) && opts != "skipped" && opts != "contradicted")
    } else {
        first.kept
    };
    #[expect(clippy::cast_precision_loss, reason = "a finding count is small")]
    let known_f = known as f64;
    let total_ms = first.durations.iter().fold(0.0, |elem, other| elem + other);
    let found_total = total(first.found);
    let offered = first.runs + first.failed + first.skipped;
    Metrics {
        name: name.to_owned(),
        runs: first.runs,
        failed: first.failed,
        skipped: first.skipped,
        skipped_rate: ratio(first.skipped, offered),
        total_ms,
        found: first.found,
        found_total,
        per_run: ratio(found_total, first.runs),
        hit_rate: ratio(first.hits, first.runs),
        kept: first.kept,
        useful,
        median: percentile(&first.durations, 50.0),
        p95: percentile(&first.durations, 95.0),
        fixed_rate: (known > 0).then(|| fixed / known_f),
        duplicate_rate: (known > 0).then(|| dropped_n / known_f),
        useful_per_min: (total_ms > 0.0).then(|| useful / (total_ms / 60_000.0)),
        cost: first.cost,
        useful_per_usd: first
            .cost
            .filter(|cost| *cost > 0.0)
            .map(|cost| useful / cost),
        verdict: verdict_of(first, found_total),
    }
}

/// The reviewer's tally, noting the order reviewers first appear in.
fn reviewer_acc<'m>(
    by: &'m mut HashMap<String, Acc>,
    order: &mut Vec<String>,
    name: &str,
) -> &'m mut Acc {
    if !by.contains_key(name) {
        order.push(name.to_owned());
    }
    by.entry(name.to_owned()).or_default()
}

/// One row per reviewer, most useful findings per minute first (those with no time last), then by name.
fn reviewer_metrics(panels: &[&Value]) -> Vec<Metrics> {
    let mut order: Vec<String> = Vec::new();
    let mut by: HashMap<String, Acc> = HashMap::new();
    for record in panels {
        let tallied: Vec<&str> = items(record, "reviewers")
            .iter()
            .filter_map(|item| text(item, "name"))
            .collect();
        for item in items(record, "reviewers") {
            let name = text(item, "name").unwrap_or_default();
            add_tally(reviewer_acc(&mut by, &mut order, name), item);
        }
        let skipped = items(record, "skipped")
            .iter()
            .filter_map(Value::as_str)
            .filter(|name| !tallied.contains(name));
        for name in skipped {
            reviewer_acc(&mut by, &mut order, name).skipped += 1.0;
        }
    }
    let mut rows: Vec<Metrics> = order
        .iter()
        .filter_map(|size| by.get(size).map(|first| metrics(size, first)))
        .collect();
    rows.sort_by(|first, second| {
        let data = second.useful_per_min.unwrap_or(-1.0) - first.useful_per_min.unwrap_or(-1.0);
        if data < 0.0 {
            return std::cmp::Ordering::Less;
        }
        if data > 0.0 {
            return std::cmp::Ordering::Greater;
        }
        let runs = second.runs - first.runs;
        if runs < 0.0 {
            return std::cmp::Ordering::Less;
        }
        if runs > 0.0 {
            return std::cmp::Ordering::Greater;
        }
        locale_compare(&first.name, &second.name)
    });
    rows
}

/// `reviewerMetrics(latestPanels(panels))` as the metrics' JSON, one per reviewer in report order.
pub(crate) fn reviewer_rows(panels: &[(String, Value)]) -> Vec<Value> {
    reviewer_metrics(&latest(panels))
        .iter()
        .map(Metrics::to_json)
        .collect()
}

fn counts_json(ch: (f64, f64, f64)) -> Value {
    let mut meta = Map::new();
    meta.insert("changeRequested".to_owned(), num(ch.0));
    meta.insert("nit".to_owned(), num(ch.1));
    meta.insert("future".to_owned(), num(ch.2));
    Value::Object(meta)
}

impl Metrics {
    fn to_json(&self) -> Value {
        let mut meta = Map::new();
        meta.insert("name".to_owned(), Value::String(self.name.clone()));
        meta.insert("runs".to_owned(), num(self.runs));
        meta.insert("failed".to_owned(), num(self.failed));
        meta.insert("skipped".to_owned(), num(self.skipped));
        meta.insert("skippedRate".to_owned(), num(self.skipped_rate));
        meta.insert("totalMs".to_owned(), num(self.total_ms));
        meta.insert("found".to_owned(), counts_json(self.found));
        meta.insert("foundTotal".to_owned(), num(self.found_total));
        meta.insert("perRun".to_owned(), num(self.per_run));
        meta.insert("hitRate".to_owned(), num(self.hit_rate));
        meta.insert("kept".to_owned(), num(self.kept));
        meta.insert("useful".to_owned(), num(self.useful));
        for (key, value) in [
            ("medianMs", self.median),
            ("p95Ms", self.p95),
            ("fixedRate", self.fixed_rate),
            ("duplicateRate", self.duplicate_rate),
            ("usefulPerMin", self.useful_per_min),
            ("costUsd", self.cost),
            ("usefulPerUsd", self.useful_per_usd),
        ] {
            if let Some(value) = value {
                meta.insert(key.to_owned(), num(value));
            }
        }
        if let Some(value) = self.verdict {
            meta.insert("verdict".to_owned(), Value::String(value.to_owned()));
        }
        Value::Object(meta)
    }
}

fn pct(elem: Option<f64>) -> String {
    elem.map_or_else(
        || "—".to_owned(),
        |elem| format!("{}%", js_str(round_js(100.0 * elem))),
    )
}

fn dur(ms: Option<f64>) -> String {
    ms.map_or_else(
        || "—".to_owned(),
        |ms| {
            if ms < 60_000.0 {
                format!("{}s", js_str(round_js(ms / 1000.0)))
            } else {
                format!("{}m", to_fixed(ms / 60_000.0, 1))
            }
        },
    )
}

fn digits(elem: Option<f64>) -> String {
    elem.map_or_else(|| "—".to_owned(), |elem| to_fixed(elem, 1))
}

/// The rows as a text table, then the reviewers worth dropping.
fn render_metrics(rows: &[Metrics]) -> Vec<String> {
    let head = [
        "Reviewer",
        "Runs",
        "Fail",
        "Skip",
        "Found",
        "/run",
        "CR",
        "Nit",
        "Fut",
        "Fixed",
        "Dup",
        "Median",
        "p95",
        "Total",
        "Useful/min",
        "Useful/$",
        "Cost",
    ];
    let body: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            vec![
                row.name.clone(),
                js_str(row.runs),
                js_str(row.failed),
                pct(Some(row.skipped_rate)),
                js_str(row.found_total),
                digits(Some(row.per_run)),
                js_str(row.found.0),
                js_str(row.found.1),
                js_str(row.found.2),
                pct(row.fixed_rate),
                pct(row.duplicate_rate),
                dur(row.median),
                dur(row.p95),
                dur(Some(row.total_ms)),
                digits(row.useful_per_min),
                digits(row.useful_per_usd),
                row.cost
                    .map_or_else(|| "—".to_owned(), |ch| format!("${}", to_fixed(ch, 2))),
            ]
        })
        .collect();
    let widths: Vec<usize> = head
        .iter()
        .enumerate()
        .map(|(idx, hours)| {
            body.iter()
                .map(|row| row.get(idx).map_or(0, |ch| ch.chars().count()))
                .fold(hours.chars().count(), usize::max)
        })
        .collect();
    let line = |cells: &[String]| {
        cells
            .iter()
            .enumerate()
            .map(|(idx, ch)| {
                let weight = widths.get(idx).copied().unwrap_or(0);
                if idx == 0 {
                    pad_end(ch, weight)
                } else {
                    pad_start(ch, weight)
                }
            })
            .collect::<Vec<_>>()
            .join("  ")
    };
    let mut out = vec![line(&head.map(str::to_owned))];
    out.extend(body.iter().map(|row| line(row)));
    let drop: Vec<&Metrics> = rows.iter().filter(|row| row.verdict.is_some()).collect();
    if !drop.is_empty() {
        out.push(String::new());
        out.push("Candidates to drop (review.exclude):".to_owned());
        for row in drop {
            let why = if row.verdict == Some("never-finds") {
                format!("found nothing in {} runs", js_str(row.runs))
            } else {
                format!("only duplicates in {} runs", js_str(row.runs))
            };
            out.push(format!("  {}: {why}", row.name));
        }
    }
    out
}

/// `statsReport` over `panels` (every review record of the window, enriched): the report as JSON or text.
#[must_use]
pub fn report(panels: &[(String, Value)], days: f64, json: bool) -> String {
    let latest = latest(panels);
    let reused = panels
        .iter()
        .filter(|path| text(&path.1, "status") == Some("mark-reused"))
        .fold(0.0, |size, _| size + 1.0);
    let rows = reviewer_metrics(&latest);
    #[expect(clippy::cast_precision_loss, reason = "a panel count is small")]
    let count = latest.len() as f64;
    let failed = latest
        .iter()
        .filter(|row| matches!(text(row, "status"), Some("failed" | "timed-out")))
        .fold(0.0, |size, _| size + 1.0);
    let sizes: Vec<f64> = latest
        .iter()
        .map(|row| {
            #[expect(clippy::cast_precision_loss, reason = "a reviewer count is small")]
            let size = items(row, "reviewers").len() as f64;
            size
        })
        .collect();
    let mean = if sizes.is_empty() {
        0.0
    } else {
        sizes.iter().fold(0.0, |first, second| first + second) / count
    };
    let drop: Vec<Value> = rows
        .iter()
        .filter(|row| row.verdict.is_some())
        .map(|row| Value::String(row.name.clone()))
        .collect();
    if json {
        let mut meta = Map::new();
        meta.insert("days".to_owned(), num(days));
        meta.insert("panels".to_owned(), num(count));
        meta.insert("reused".to_owned(), num(reused));
        meta.insert("failedPanels".to_owned(), num(failed));
        meta.insert("meanPanelSize".to_owned(), num(mean));
        meta.insert(
            "reviewers".to_owned(),
            Value::Array(rows.iter().map(Metrics::to_json).collect()),
        );
        meta.insert("drop".to_owned(), Value::Array(drop));
        return serde_json::to_string_pretty(&Value::Object(meta)).unwrap_or_default();
    }
    if latest.is_empty() {
        return format!(
            "No mob-review panels recorded in the last {} days.",
            js_str(days)
        );
    }
    let head = format!(
        "{} panels in the last {} days, {} reviewers per panel on average{}{}.",
        js_str(count),
        js_str(days),
        to_fixed(mean, 1),
        if reused > 0.0 {
            format!(", {} skipped as already reviewed", js_str(reused))
        } else {
            String::new()
        },
        if failed > 0.0 {
            format!(", {} failed", js_str(failed))
        } else {
            String::new()
        },
    );
    let mut lines = vec![head, String::new()];
    lines.extend(render_metrics(&rows));
    lines.join("\n")
}
