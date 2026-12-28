//! Figures over time: per ended workspace, and per merged PR.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::buckets::{self, Offset, Size};
use crate::deps::Deps;
use crate::num::{num, to_i64};
use crate::parts::WsPart;
use crate::prs::{self, Merged};

/// The figures graphed: the wire name and what one check adds to its workspace's total.
const METRICS: [Metric; 2] = [("run", |run, _| run), ("queue", |_, queued| queued)];

type Metric = (&'static str, fn(f64, f64) -> f64);

/// The figures graphed per merged PR: the wire name and the PR's count.
const PR_METRICS: [PrMetric; 3] = [
    ("runs", |pr| pr.runs),
    ("failed", |pr| pr.failed),
    ("reruns", |pr| pr.reruns),
];

type PrMetric = (&'static str, fn(&Merged<'_>) -> f64);

/// How a series names and rounds its mean and median.
#[derive(Clone, Copy)]
struct Unit {
    mean: &'static str,
    median: &'static str,
    round: fn(f64) -> f64,
}

const MILLIS: Unit = Unit {
    mean: "meanMs",
    median: "medianMs",
    round: f64::round,
};

/// A count per PR, to one decimal.
const COUNT: Unit = Unit {
    mean: "mean",
    median: "median",
    round: |value| (value * 10.0).round() / 10.0,
};

/// Each ended workspace's end and its check totals.
struct Ended<'a> {
    at: f64,
    /// `(run, queued)` summed per repo.
    repos: BTreeMap<&'a str, (f64, f64)>,
}

impl<'a> Ended<'a> {
    fn of(part: &'a WsPart) -> Option<Self> {
        let repos = part.lean.checks.iter().map(|check| check.run()).fold(
            BTreeMap::new(),
            |mut repos: BTreeMap<&str, (f64, f64)>, check| {
                let total = repos.entry(check.repo).or_default();
                total.0 += check.run_ms;
                total.1 += check.queued_ms;
                repos
            },
        );

        (!repos.is_empty()).then_some(Self {
            at: part.last_at?,
            repos,
        })
    }

    /// Its `(run, queued)` total in `repo`, or over every repo.
    fn total(&self, repo: Option<&str>) -> Option<(f64, f64)> {
        repo.map_or_else(
            || {
                Some(
                    self.repos
                        .values()
                        .fold((0.0, 0.0), |sum, one| (sum.0 + one.0, sum.1 + one.1)),
                )
            },
            |repo| self.repos.get(repo).copied(),
        )
    }
}

fn optional(map: &mut Map<String, Value>, key: &str, value: Option<f64>, unit: Unit) {
    if let Some(value) = value {
        map.insert(key.to_owned(), num((unit.round)(value)));
    }
}

/// A local wall time as its date, with the time of day for buckets shorter than a day.
fn label(wall_ms: f64, size: Size) -> String {
    let at = u64::try_from(to_i64(wall_ms)).unwrap_or(0);
    let date = ob_time::date_text(at);

    match size {
        Size::Day | Size::Week => date,
        Size::FiveMinutes | Size::Hour => {
            let clock = ob_time::clock_text(at);
            format!("{date} {}", clock.get(..5).unwrap_or_default())
        }
    }
}

/// The span graphed and how it is cut.
#[derive(Clone, Copy)]
struct Window<'a> {
    range: (f64, f64),
    size: Size,
    offset: &'a Offset<'a>,
}

/// One series over `(at, value)` points.
fn one_series(
    (name, unit): (&str, Unit),
    repo: Option<&str>,
    points: &[(f64, f64)],
    Window {
        range,
        size,
        offset,
    }: Window<'_>,
) -> Value {
    let values: Vec<f64> = points.iter().map(|(_, value)| *value).collect();
    let rows = buckets::buckets(points, range, size, offset)
        .into_iter()
        .map(|bucket| {
            let mut row = Map::new();
            row.insert("startMs".to_owned(), num(bucket.start_ms));
            row.insert("label".to_owned(), Value::from(label(bucket.wall_ms, size)));
            optional(&mut row, unit.mean, bucket.mean, unit);
            optional(&mut row, unit.median, bucket.median, unit);
            row.insert("count".to_owned(), Value::from(bucket.count));
            Value::Object(row)
        })
        .collect();
    let mut series = Map::new();
    series.insert("metric".to_owned(), Value::from(name));
    if let Some(repo) = repo {
        series.insert("repo".to_owned(), Value::from(repo));
    }
    optional(&mut series, unit.mean, buckets::mean(&values), unit);
    series.insert("count".to_owned(), Value::from(values.len()));
    series.insert("buckets".to_owned(), Value::Array(rows));
    Value::Object(series)
}

/// The PRs merged in the window, one each however many workspaces link it.
fn merged_prs<'a>(
    all: &'a [(String, Arc<WsPart>)],
    deps: &'a Deps,
    (from, now): (f64, f64),
) -> Vec<Merged<'a>> {
    all.iter()
        .filter(|(ws, _)| !ws.starts_with("review-"))
        .filter_map(|(ws, part)| Some(prs::merged(&part.prs, deps.links.get(ws)?)))
        .flatten()
        .filter(|pr| pr.at >= from && pr.at <= now)
        .fold(BTreeMap::new(), |mut found, pr| {
            found
                .entry(pr.key)
                .and_modify(|sum: &mut Merged<'_>| {
                    sum.runs += pr.runs;
                    sum.failed += pr.failed;
                    sum.reruns += pr.reruns;
                })
                .or_insert(pr);
            found
        })
        .into_values()
        .collect()
}

/// Each per-PR metric over every repo, then per repo; none when nothing merged.
fn pr_series(merged: &[Merged<'_>], window: Window<'_>) -> Vec<Value> {
    let repos: BTreeSet<&str> = merged.iter().map(|pr| pr.repo).collect();

    (!merged.is_empty())
        .then(|| std::iter::once(None).chain(repos.into_iter().map(Some)))
        .into_iter()
        .flatten()
        .flat_map(|repo| PR_METRICS.into_iter().map(move |metric| (metric, repo)))
        .map(|((name, pick), repo)| {
            let points: Vec<(f64, f64)> = merged
                .iter()
                .filter(|pr| repo.is_none_or(|repo| pr.repo == repo))
                .map(|pr| (pr.at, pick(pr)))
                .collect();
            one_series((name, COUNT), repo, &points, window)
        })
        .collect()
}

/// The trends of the window from `since`: none for all time. A workspace `deps` lists has not ended.
pub(crate) fn view(
    all: &[(String, Arc<WsPart>)],
    deps: &Deps,
    (since, now): (Option<f64>, f64),
    offset: &Offset<'_>,
) -> Value {
    let history_start = all
        .iter()
        .filter_map(|(_, part)| part.first_at)
        .reduce(f64::min);
    let from = since.or(history_start).unwrap_or(now);
    let size = Size::over(now - from);
    let ended: Vec<Ended<'_>> = all
        .iter()
        .filter(|(ws, _)| !deps.lists(ws))
        .filter_map(|(_, part)| Ended::of(part))
        .filter(|ws| ws.at >= from && ws.at <= now)
        .collect();
    let window = Window {
        range: (from, now),
        size,
        offset,
    };
    let repos: BTreeSet<&str> = ended
        .iter()
        .flat_map(|ws| ws.repos.keys().copied())
        .collect();
    let series = (!ended.is_empty())
        .then(|| std::iter::once(None).chain(repos.into_iter().map(Some)))
        .into_iter()
        .flatten()
        .flat_map(|repo| METRICS.into_iter().map(move |metric| (metric, repo)))
        .map(|((name, pick), repo)| {
            let points: Vec<(f64, f64)> = ended
                .iter()
                .filter_map(|ws| {
                    let (run, queued) = ws.total(repo)?;
                    Some((ws.at, pick(run, queued)))
                })
                .collect();
            one_series((name, MILLIS), repo, &points, window)
        })
        .collect();

    let mut view = Map::new();
    view.insert("bucket".to_owned(), Value::from(size.label()));
    if let Some(start) = history_start.filter(|start| since.is_none_or(|since| since < *start)) {
        let local = offset(start).mul_add(60_000.0, start);
        view.insert(
            "historyStart".to_owned(),
            Value::from(label(local, Size::Day)),
        );
    }
    view.insert("series".to_owned(), Value::Array(series));
    let prs = pr_series(&merged_prs(all, deps, (from, now)), window);
    if !prs.is_empty() {
        view.insert("prs".to_owned(), Value::Array(prs));
    }
    Value::Object(view)
}
