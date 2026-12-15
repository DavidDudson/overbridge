//! Per-job time of the server's periodic passes, folded from the job records (`src/job-stats.ts`).

use serde_json::{Map, Value};

use crate::num::{js_str, num, round_js, to_fixed};
use crate::record::JobRun;
use crate::report::{pad_end, pad_start};
use crate::repos::locale_compare;

/// `percentile` of the review metrics: the value at the ceiling rank, none for an empty list.
#[must_use]
pub(crate) fn percentile(values: &[f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        clippy::suboptimal_flops,
        reason = "a rank into a list: a small non-negative whole number; the product rounds as JavaScript does, not fused"
    )]
    let at = {
        let last = sorted.len().saturating_sub(1);
        let product = (p / 100.0) * sorted.len() as f64;
        ((product.ceil() - 1.0).max(0.0) as usize).min(last)
    };
    sorted.get(at).copied()
}

/// One job under one implementation.
#[derive(Debug)]
pub struct Row {
    job: String,
    imp: String,
    runs: f64,
    p50: f64,
    p95: f64,
    max: f64,
    total: f64,
    timeouts: f64,
    errors: f64,
    skipped: f64,
    cpu: f64,
    children: f64,
    gh: f64,
    busy: Option<f64>,
}

fn count(n: usize) -> f64 {
    u32::try_from(n).map_or_else(|_| f64::from(u32::MAX), f64::from)
}

fn sum(runs: &[&JobRun], pick: impl Fn(&JobRun) -> Option<f64>) -> f64 {
    runs.iter().fold(0.0, |a, r| a + pick(r).unwrap_or(0.0))
}

/// One row per job and implementation, most time first. `window_ms` turns the total into a busy share.
#[must_use]
pub fn rows(records: &[&JobRun], window_ms: Option<f64>) -> Vec<Row> {
    let mut groups: Vec<(&str, &str, Vec<&JobRun>)> = Vec::new();
    for r in records {
        let imp = r.imp.as_deref().unwrap_or("ts");
        if let Some(g) = groups.iter_mut().find(|g| g.0 == r.job && g.1 == imp) {
            g.2.push(r);
        } else {
            groups.push((&r.job, imp, vec![r]));
        }
    }
    let mut out: Vec<Row> = groups
        .into_iter()
        .map(|(job, imp, all)| {
            let ran: Vec<&JobRun> = all
                .iter()
                .copied()
                .filter(|r| r.outcome != "skipped")
                .collect();
            let times: Vec<f64> = ran.iter().map(|r| r.ms).collect();
            let total = times.iter().fold(0.0, |a, b| a + b);
            let outcome = |name: &str| count(ran.iter().filter(|r| r.outcome == name).count());
            Row {
                job: job.to_owned(),
                imp: imp.to_owned(),
                runs: count(ran.len()),
                p50: percentile(&times, 50.0).unwrap_or(0.0),
                p95: percentile(&times, 95.0).unwrap_or(0.0),
                max: times.iter().copied().reduce(f64::max).unwrap_or(0.0),
                total,
                timeouts: outcome("timeout"),
                errors: outcome("error"),
                skipped: count(all.len().saturating_sub(ran.len())),
                cpu: sum(&ran, |r| r.cpu_ms),
                children: sum(&ran, |r| r.children),
                gh: sum(&ran, |r| r.gh),
                busy: window_ms.filter(|w| *w > 0.0).map(|w| (total / w).min(1.0)),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.total
            .total_cmp(&a.total)
            .then_with(|| locale_compare(&a.job, &b.job))
            .then_with(|| locale_compare(&a.imp, &b.imp))
    });
    out
}

/// The rows as the JSON the TypeScript command prints.
#[must_use]
pub fn to_json(rows: &[Row]) -> Value {
    Value::Array(
        rows.iter()
            .map(|r| {
                let mut m = Map::new();
                m.insert("job".to_owned(), Value::String(r.job.clone()));
                m.insert("impl".to_owned(), Value::String(r.imp.clone()));
                m.insert("runs".to_owned(), num(r.runs));
                m.insert("p50Ms".to_owned(), num(r.p50));
                m.insert("p95Ms".to_owned(), num(r.p95));
                m.insert("maxMs".to_owned(), num(r.max));
                m.insert("totalMs".to_owned(), num(r.total));
                m.insert("timeouts".to_owned(), num(r.timeouts));
                m.insert("errors".to_owned(), num(r.errors));
                m.insert("skipped".to_owned(), num(r.skipped));
                m.insert("cpuMs".to_owned(), num(r.cpu));
                m.insert("children".to_owned(), num(r.children));
                m.insert("gh".to_owned(), num(r.gh));
                if let Some(busy) = r.busy {
                    m.insert("busy".to_owned(), num(busy));
                }
                Value::Object(m)
            })
            .collect(),
    )
}

fn ms_text(n: f64) -> String {
    if n >= 1000.0 {
        format!("{}s", to_fixed(n / 1000.0, 1))
    } else {
        format!("{}ms", js_str(round_js(n)))
    }
}

/// `--by jobs` as text.
#[must_use]
pub fn lines(rows: &[Row]) -> Vec<String> {
    if rows.is_empty() {
        return vec!["no job runs recorded yet: the server records each periodic pass".to_owned()];
    }
    let width = rows
        .iter()
        .map(|r| r.job.encode_utf16().count())
        .fold(10, usize::max);
    let mut out = vec![format!(
        "{} {} {} {} {} {} {} {} {} {} {} {} {} {}",
        pad_end("job", width),
        pad_end("impl", 4),
        pad_start("runs", 6),
        pad_start("p50", 7),
        pad_start("p95", 7),
        pad_start("max", 7),
        pad_start("total", 8),
        pad_start("busy", 6),
        pad_start("timeout", 8),
        pad_start("error", 6),
        pad_start("skipped", 8),
        pad_start("cpu", 7),
        pad_start("children", 9),
        pad_start("gh", 6),
    )];
    for r in rows {
        let busy = r.busy.map_or_else(
            || "-".to_owned(),
            |b| format!("{}%", to_fixed(b * 100.0, 1)),
        );
        out.push(format!(
            "{} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            pad_end(&r.job, width),
            pad_end(&r.imp, 4),
            pad_start(&js_str(r.runs), 6),
            pad_start(&ms_text(r.p50), 7),
            pad_start(&ms_text(r.p95), 7),
            pad_start(&ms_text(r.max), 7),
            pad_start(&ms_text(r.total), 8),
            pad_start(&busy, 6),
            pad_start(&js_str(r.timeouts), 8),
            pad_start(&js_str(r.errors), 6),
            pad_start(&js_str(r.skipped), 8),
            pad_start(&ms_text(r.cpu), 7),
            pad_start(&js_str(r.children), 9),
            pad_start(&js_str(r.gh), 6),
        ));
    }
    out
}
