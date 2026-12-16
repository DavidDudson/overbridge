//! Per-job time of the server's periodic passes, folded from the job records (`src/job-stats.ts`).

use serde_json::{Map, Value};

use crate::num::{js_str, num, round_js, to_fixed};
use crate::record::JobRun;
use crate::report::{pad_end, pad_start};
use crate::repos::locale_compare;

/// `percentile` of the review metrics: the value at the ceiling rank, none for an empty list.
#[must_use]
pub(crate) fn percentile(values: &[f64], path: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a rank into a list: a small non-negative whole number; the product rounds as JavaScript does, not fused"
    )]
    let at = {
        let last = sorted.len().saturating_sub(1);
        let product = (path / 100.0) * sorted.len() as f64;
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

fn count(size: usize) -> f64 {
    u32::try_from(size).map_or_else(|_| f64::from(u32::MAX), f64::from)
}

fn sum(runs: &[&JobRun], pick: impl Fn(&JobRun) -> Option<f64>) -> f64 {
    runs.iter()
        .fold(0.0, |first, row| first + pick(row).unwrap_or(0.0))
}

/// One row per job and implementation, most time first. `window_ms` turns the total into a busy share.
#[must_use]
pub fn rows(records: &[&JobRun], window_ms: Option<f64>) -> Vec<Row> {
    let mut groups: Vec<(&str, &str, Vec<&JobRun>)> = Vec::new();
    for row in records {
        let imp = row.imp.as_deref().unwrap_or("ts");
        if let Some(group) = groups
            .iter_mut()
            .find(|group| group.0 == row.job && group.1 == imp)
        {
            group.2.push(row);
        } else {
            groups.push((&row.job, imp, vec![row]));
        }
    }
    let mut out: Vec<Row> = groups
        .into_iter()
        .map(|(job, imp, all)| {
            let ran: Vec<&JobRun> = all
                .iter()
                .copied()
                .filter(|row| row.outcome != "skipped")
                .collect();
            let times: Vec<f64> = ran.iter().map(|row| row.ms).collect();
            let total = times.iter().fold(0.0, |first, second| first + second);
            let outcome = |name: &str| count(ran.iter().filter(|row| row.outcome == name).count());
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
                cpu: sum(&ran, |row| row.cpu_ms),
                children: sum(&ran, |row| row.children),
                gh: sum(&ran, |row| row.gh),
                busy: window_ms
                    .filter(|weight| *weight > 0.0)
                    .map(|weight| (total / weight).min(1.0)),
            }
        })
        .collect();
    out.sort_by(|first, second| {
        second
            .total
            .total_cmp(&first.total)
            .then_with(|| locale_compare(&first.job, &second.job))
            .then_with(|| locale_compare(&first.imp, &second.imp))
    });
    out
}

/// The rows as the JSON the TypeScript command prints.
#[must_use]
pub fn to_json(rows: &[Row]) -> Value {
    Value::Array(
        rows.iter()
            .map(|row| {
                let mut meta = Map::new();
                meta.insert("job".to_owned(), Value::String(row.job.clone()));
                meta.insert("impl".to_owned(), Value::String(row.imp.clone()));
                meta.insert("runs".to_owned(), num(row.runs));
                meta.insert("p50Ms".to_owned(), num(row.p50));
                meta.insert("p95Ms".to_owned(), num(row.p95));
                meta.insert("maxMs".to_owned(), num(row.max));
                meta.insert("totalMs".to_owned(), num(row.total));
                meta.insert("timeouts".to_owned(), num(row.timeouts));
                meta.insert("errors".to_owned(), num(row.errors));
                meta.insert("skipped".to_owned(), num(row.skipped));
                meta.insert("cpuMs".to_owned(), num(row.cpu));
                meta.insert("children".to_owned(), num(row.children));
                meta.insert("gh".to_owned(), num(row.gh));
                if let Some(busy) = row.busy {
                    meta.insert("busy".to_owned(), num(busy));
                }
                Value::Object(meta)
            })
            .collect(),
    )
}

fn ms_text(size: f64) -> String {
    if size >= 1000.0 {
        format!("{}s", to_fixed(size / 1000.0, 1))
    } else {
        format!("{}ms", js_str(round_js(size)))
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
        .map(|row| row.job.encode_utf16().count())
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
    for row in rows {
        let busy = row.busy.map_or_else(
            || "-".to_owned(),
            |second| format!("{}%", to_fixed(second * 100.0, 1)),
        );
        out.push(format!(
            "{} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            pad_end(&row.job, width),
            pad_end(&row.imp, 4),
            pad_start(&js_str(row.runs), 6),
            pad_start(&ms_text(row.p50), 7),
            pad_start(&ms_text(row.p95), 7),
            pad_start(&ms_text(row.max), 7),
            pad_start(&ms_text(row.total), 8),
            pad_start(&busy, 6),
            pad_start(&js_str(row.timeouts), 8),
            pad_start(&js_str(row.errors), 6),
            pad_start(&js_str(row.skipped), 8),
            pad_start(&ms_text(row.cpu), 7),
            pad_start(&js_str(row.children), 9),
            pad_start(&js_str(row.gh), 6),
        ));
    }
    out
}
