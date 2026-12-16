//! `overbridge history --by reviews`: what each mob-review reviewer found over the window (`statsReport` of `src/review-metrics.ts`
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

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn items<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// `changeRequested + nit + future` of the counts at `key`.
fn counts(v: &Value, key: &str) -> (f64, f64, f64) {
    let c = v.get(key).unwrap_or(&Value::Null);
    (
        field(c, "changeRequested"),
        field(c, "nit"),
        field(c, "future"),
    )
}

fn total((a, b, c): (f64, f64, f64)) -> f64 {
    a + b + c
}

/// A panel that actually reviewed the tree: a reused mark or a skipped run says nothing about the reviewers.
fn ran_panel(record: &Value) -> bool {
    !matches!(text(record, "status"), Some("mark-reused" | "skipped"))
}

/// The newest record per reviewed tree (a rerun replaces the earlier aggregate) among the panels that ran, oldest key first.
fn latest(panels: &[(String, Value)]) -> Vec<&Value> {
    let mut kept: Vec<&Value> = panels
        .iter()
        .map(|p| &p.1)
        .filter(|r| ran_panel(r))
        .collect();
    kept.sort_by(|a, b| field(a, "at").total_cmp(&field(b, "at")));
    let mut position: HashMap<String, usize> = HashMap::new();
    let mut slots: Vec<&Value> = Vec::new();
    for (i, r) in kept.into_iter().enumerate() {
        let key = match text(r, "tree").filter(|t| !t.is_empty()) {
            Some(tree) => format!("{}:{tree}", text(r, "repo").unwrap_or("")),
            None => format!("#{i}"),
        };
        if let Some(p) = position.get(&key) {
            if let Some(slot) = slots.get_mut(*p) {
                *slot = r;
            }
        } else {
            position.insert(key, slots.len());
            slots.push(r);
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

fn add_tally(a: &mut Acc, t: &Value) {
    let status = text(t, "status");
    if matches!(status, Some("failed" | "timed-out")) {
        a.failed += 1.0;
        return;
    }
    if status == Some("skipped") || t.get("inScope").and_then(Value::as_bool) != Some(true) {
        a.skipped += 1.0;
        return;
    }
    a.runs += 1.0;
    let found = counts(t, "found");
    a.found = (
        a.found.0 + found.0,
        a.found.1 + found.1,
        a.found.2 + found.2,
    );
    a.kept += total(counts(t, "kept"));
    if total(found) > 0.0 {
        a.hits += 1.0;
    }
    if let Some(ms) = t.get("ms").and_then(Value::as_f64) {
        a.durations.push(ms);
    }
    if let Some(cost) = t.get("costUsd").and_then(Value::as_f64) {
        a.cost = Some(a.cost.unwrap_or(0.0) + cost);
    }
    for f in items(t, "findings") {
        a.outcomes
            .push(text(f, "outcome").unwrap_or_default().to_owned());
    }
}

/// Nearest-rank percentile of `values` (any order); none with none.
fn percentile(values: &[f64], p: f64) -> Option<f64> {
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
    let rank = ((p / 100.0 * sorted.len() as f64).ceil() - 1.0).max(0.0) as usize;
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

fn metrics(name: &str, a: &Acc) -> Metrics {
    let known = a.outcomes.len();
    let count = |keep: &dyn Fn(&str) -> bool| -> f64 {
        a.outcomes
            .iter()
            .filter(|o| keep(o))
            .fold(0.0, |n, _| n + 1.0)
    };
    let dropped_n = count(&|o| DROPPED.contains(&o));
    let fixed = count(&|o| o == "fixed");
    let useful = if known > 0 {
        count(&|o| !DROPPED.contains(&o) && o != "skipped" && o != "contradicted")
    } else {
        a.kept
    };
    #[expect(clippy::cast_precision_loss, reason = "a finding count is small")]
    let known_f = known as f64;
    let total_ms = a.durations.iter().fold(0.0, |x, y| x + y);
    let found_total = total(a.found);
    let offered = a.runs + a.failed + a.skipped;
    let mut m = Metrics {
        name: name.to_owned(),
        runs: a.runs,
        failed: a.failed,
        skipped: a.skipped,
        skipped_rate: if offered > 0.0 {
            a.skipped / offered
        } else {
            0.0
        },
        total_ms,
        found: a.found,
        found_total,
        per_run: if a.runs > 0.0 {
            found_total / a.runs
        } else {
            0.0
        },
        hit_rate: if a.runs > 0.0 { a.hits / a.runs } else { 0.0 },
        kept: a.kept,
        useful,
        median: percentile(&a.durations, 50.0),
        p95: percentile(&a.durations, 95.0),
        fixed_rate: None,
        duplicate_rate: None,
        useful_per_min: None,
        cost: None,
        useful_per_usd: None,
        verdict: None,
    };
    if known > 0 {
        m.fixed_rate = Some(fixed / known_f);
        m.duplicate_rate = Some(dropped_n / known_f);
    }
    if total_ms > 0.0 {
        m.useful_per_min = Some(useful / (total_ms / 60_000.0));
    }
    if let Some(cost) = a.cost {
        m.cost = Some(cost);
        if cost > 0.0 {
            m.useful_per_usd = Some(useful / cost);
        }
    }
    if a.runs >= NEVER_MIN_RUNS {
        if found_total == 0.0 {
            m.verdict = Some("never-finds");
        } else if known > 0 && a.outcomes.iter().all(|o| DROPPED.contains(&o.as_str())) {
            m.verdict = Some("only-duplicates");
        }
    }
    m
}

/// One row per reviewer, most useful findings per minute first (those with no time last), then by name.
fn reviewer_metrics(panels: &[&Value]) -> Vec<Metrics> {
    let mut order: Vec<String> = Vec::new();
    let mut by: HashMap<String, Acc> = HashMap::new();
    for record in panels {
        let tallied: Vec<&str> = items(record, "reviewers")
            .iter()
            .filter_map(|t| text(t, "name"))
            .collect();
        for t in items(record, "reviewers") {
            let name = text(t, "name").unwrap_or_default();
            if !by.contains_key(name) {
                order.push(name.to_owned());
            }
            add_tally(by.entry(name.to_owned()).or_default(), t);
        }
        for name in items(record, "skipped").iter().filter_map(Value::as_str) {
            if !tallied.contains(&name) {
                if !by.contains_key(name) {
                    order.push(name.to_owned());
                }
                by.entry(name.to_owned()).or_default().skipped += 1.0;
            }
        }
    }
    let mut rows: Vec<Metrics> = order
        .iter()
        .filter_map(|n| by.get(n).map(|a| metrics(n, a)))
        .collect();
    rows.sort_by(|a, b| {
        let d = b.useful_per_min.unwrap_or(-1.0) - a.useful_per_min.unwrap_or(-1.0);
        if d < 0.0 {
            return std::cmp::Ordering::Less;
        }
        if d > 0.0 {
            return std::cmp::Ordering::Greater;
        }
        let runs = b.runs - a.runs;
        if runs < 0.0 {
            return std::cmp::Ordering::Less;
        }
        if runs > 0.0 {
            return std::cmp::Ordering::Greater;
        }
        locale_compare(&a.name, &b.name)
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

fn counts_json(c: (f64, f64, f64)) -> Value {
    let mut m = Map::new();
    m.insert("changeRequested".to_owned(), num(c.0));
    m.insert("nit".to_owned(), num(c.1));
    m.insert("future".to_owned(), num(c.2));
    Value::Object(m)
}

impl Metrics {
    fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("name".to_owned(), Value::String(self.name.clone()));
        m.insert("runs".to_owned(), num(self.runs));
        m.insert("failed".to_owned(), num(self.failed));
        m.insert("skipped".to_owned(), num(self.skipped));
        m.insert("skippedRate".to_owned(), num(self.skipped_rate));
        m.insert("totalMs".to_owned(), num(self.total_ms));
        m.insert("found".to_owned(), counts_json(self.found));
        m.insert("foundTotal".to_owned(), num(self.found_total));
        m.insert("perRun".to_owned(), num(self.per_run));
        m.insert("hitRate".to_owned(), num(self.hit_rate));
        m.insert("kept".to_owned(), num(self.kept));
        m.insert("useful".to_owned(), num(self.useful));
        for (key, v) in [
            ("medianMs", self.median),
            ("p95Ms", self.p95),
            ("fixedRate", self.fixed_rate),
            ("duplicateRate", self.duplicate_rate),
            ("usefulPerMin", self.useful_per_min),
            ("costUsd", self.cost),
            ("usefulPerUsd", self.useful_per_usd),
        ] {
            if let Some(v) = v {
                m.insert(key.to_owned(), num(v));
            }
        }
        if let Some(v) = self.verdict {
            m.insert("verdict".to_owned(), Value::String(v.to_owned()));
        }
        Value::Object(m)
    }
}

fn pct(x: Option<f64>) -> String {
    x.map_or_else(
        || "—".to_owned(),
        |x| format!("{}%", js_str(round_js(100.0 * x))),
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

fn digits(x: Option<f64>) -> String {
    x.map_or_else(|| "—".to_owned(), |x| to_fixed(x, 1))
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
        .map(|r| {
            vec![
                r.name.clone(),
                js_str(r.runs),
                js_str(r.failed),
                pct(Some(r.skipped_rate)),
                js_str(r.found_total),
                digits(Some(r.per_run)),
                js_str(r.found.0),
                js_str(r.found.1),
                js_str(r.found.2),
                pct(r.fixed_rate),
                pct(r.duplicate_rate),
                dur(r.median),
                dur(r.p95),
                dur(Some(r.total_ms)),
                digits(r.useful_per_min),
                digits(r.useful_per_usd),
                r.cost
                    .map_or_else(|| "—".to_owned(), |c| format!("${}", to_fixed(c, 2))),
            ]
        })
        .collect();
    let widths: Vec<usize> = head
        .iter()
        .enumerate()
        .map(|(i, h)| {
            body.iter()
                .map(|r| r.get(i).map_or(0, |c| c.chars().count()))
                .fold(h.chars().count(), usize::max)
        })
        .collect();
    let line = |cells: &[String]| {
        cells
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let w = widths.get(i).copied().unwrap_or(0);
                if i == 0 {
                    pad_end(c, w)
                } else {
                    pad_start(c, w)
                }
            })
            .collect::<Vec<_>>()
            .join("  ")
    };
    let mut out = vec![line(&head.map(str::to_owned))];
    out.extend(body.iter().map(|r| line(r)));
    let drop: Vec<&Metrics> = rows.iter().filter(|r| r.verdict.is_some()).collect();
    if !drop.is_empty() {
        out.push(String::new());
        out.push("Candidates to drop (review.exclude):".to_owned());
        for r in drop {
            let why = if r.verdict == Some("never-finds") {
                format!("found nothing in {} runs", js_str(r.runs))
            } else {
                format!("only duplicates in {} runs", js_str(r.runs))
            };
            out.push(format!("  {}: {why}", r.name));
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
        .filter(|p| text(&p.1, "status") == Some("mark-reused"))
        .fold(0.0, |n, _| n + 1.0);
    let rows = reviewer_metrics(&latest);
    #[expect(clippy::cast_precision_loss, reason = "a panel count is small")]
    let count = latest.len() as f64;
    let failed = latest
        .iter()
        .filter(|r| matches!(text(r, "status"), Some("failed" | "timed-out")))
        .fold(0.0, |n, _| n + 1.0);
    let sizes: Vec<f64> = latest
        .iter()
        .map(|r| {
            #[expect(clippy::cast_precision_loss, reason = "a reviewer count is small")]
            let n = items(r, "reviewers").len() as f64;
            n
        })
        .collect();
    let mean = if sizes.is_empty() {
        0.0
    } else {
        sizes.iter().fold(0.0, |a, b| a + b) / count
    };
    let drop: Vec<Value> = rows
        .iter()
        .filter(|r| r.verdict.is_some())
        .map(|r| Value::String(r.name.clone()))
        .collect();
    if json {
        let mut m = Map::new();
        m.insert("days".to_owned(), num(days));
        m.insert("panels".to_owned(), num(count));
        m.insert("reused".to_owned(), num(reused));
        m.insert("failedPanels".to_owned(), num(failed));
        m.insert("meanPanelSize".to_owned(), num(mean));
        m.insert(
            "reviewers".to_owned(),
            Value::Array(rows.iter().map(Metrics::to_json).collect()),
        );
        m.insert("drop".to_owned(), Value::Array(drop));
        return serde_json::to_string_pretty(&Value::Object(m)).unwrap_or_default();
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
