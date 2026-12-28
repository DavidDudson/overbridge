//! Figures over time, for workspaces that have ended and PRs that merged.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use num_traits::ToPrimitive as _;
use serde_json::{Map, Value};

use crate::buckets::{self, Offset, Size};
use crate::deps::Deps;
use crate::num::{num, to_i64};
use crate::parts::WsPart;
use crate::prs::MergedPr;
use crate::reach::Life;
use crate::stages::STAGE_ORDER;

/// The figures graphed: the wire name and what one check adds to its workspace's total.
const METRICS: [Metric; 2] = [("run", |run, _| run), ("queue", |_, queued| queued)];

type Metric = (&'static str, fn(f64, f64) -> f64);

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

fn optional(map: &mut Map<String, Value>, key: &str, value: Option<f64>) {
    if let Some(value) = value {
        map.insert(key.to_owned(), num(value.round()));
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

/// The mean, sample count and buckets of `(at, value)` points.
fn put_points(series: &mut Map<String, Value>, points: &[(f64, f64)], window: Window<'_>) {
    let Window {
        range,
        size,
        offset,
    } = window;
    let values: Vec<f64> = points.iter().map(|(_, value)| *value).collect();
    let rows = buckets::buckets(points, range, size, offset)
        .into_iter()
        .map(|bucket| {
            let mut row = Map::new();
            row.insert("startMs".to_owned(), num(bucket.start_ms));
            row.insert("label".to_owned(), Value::from(label(bucket.wall_ms, size)));
            optional(&mut row, "meanMs", bucket.mean);
            optional(&mut row, "medianMs", bucket.median);
            row.insert("count".to_owned(), Value::from(bucket.count));
            Value::Object(row)
        })
        .collect();
    optional(series, "meanMs", buckets::mean(&values));
    series.insert("count".to_owned(), Value::from(values.len()));
    series.insert("buckets".to_owned(), Value::Array(rows));
}

/// The time to reach each stage, in lifecycle order, over the lives that ended in the window; a stage none entered has no series.
fn reach_series(all: &[(String, Arc<WsPart>)], deps: &Deps, window: Window<'_>) -> Vec<Value> {
    let (from, now) = window.range;
    let ended: Vec<&Life> = all
        .iter()
        .flat_map(|(ws, part)| {
            let listed = deps.lists(ws);
            part.lives
                .iter()
                .filter(move |life| life.removed() || !listed)
        })
        .filter(|life| life.end() >= from && life.end() <= now)
        .collect();

    STAGE_ORDER
        .iter()
        .enumerate()
        .filter_map(|(stage, name)| {
            let points: Vec<(f64, f64)> = ended
                .iter()
                .filter_map(|life| Some((life.end(), life.took(stage)?)))
                .collect();
            (!points.is_empty()).then(|| {
                let mut series = Map::new();
                series.insert("stage".to_owned(), Value::from(*name));
                put_points(&mut series, &points, window);
                Value::Object(series)
            })
        })
        .collect()
}

fn one_series(
    (name, pick): Metric,
    repo: Option<&str>,
    ended: &[Ended<'_>],
    window: Window<'_>,
) -> Value {
    let points: Vec<(f64, f64)> = ended
        .iter()
        .filter_map(|ws| {
            let (run, queued) = ws.total(repo)?;
            Some((ws.at, pick(run, queued)))
        })
        .collect();
    let mut series = Map::new();
    series.insert("metric".to_owned(), Value::from(name));
    if let Some(repo) = repo {
        series.insert("repo".to_owned(), Value::from(repo));
    }
    put_points(&mut series, &points, window);
    Value::Object(series)
}

/// One thing that took turns, placed where it finished.
struct Took<'a> {
    at: f64,
    repo: Option<&'a str>,
    turns: f64,
}

fn tenths(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn put_turns(map: &mut Map<String, Value>, key: &str, value: Option<f64>) {
    if let Some(value) = value {
        map.insert(key.to_owned(), num(tenths(value)));
    }
}

/// The turns series of `per` over every repo, or one.
fn turns_series(
    per: &str,
    repo: Option<&str>,
    took: &[Took<'_>],
    Window {
        range,
        size,
        offset,
    }: Window<'_>,
) -> Option<Value> {
    let points: Vec<(f64, f64)> = took
        .iter()
        .filter(|one| repo.is_none() || one.repo == repo)
        .map(|one| (one.at, one.turns))
        .collect();
    if points.is_empty() {
        return None;
    }
    let values: Vec<f64> = points.iter().map(|(_, value)| *value).collect();
    let rows = buckets::buckets(&points, range, size, offset)
        .into_iter()
        .map(|bucket| {
            let mut row = Map::new();
            row.insert("startMs".to_owned(), num(bucket.start_ms));
            row.insert("label".to_owned(), Value::from(label(bucket.wall_ms, size)));
            put_turns(&mut row, "mean", bucket.mean);
            put_turns(&mut row, "median", bucket.median);
            row.insert("count".to_owned(), Value::from(bucket.count));
            Value::Object(row)
        })
        .collect();
    let mut series = Map::new();
    series.insert("per".to_owned(), Value::from(per));
    if let Some(repo) = repo {
        series.insert("repo".to_owned(), Value::from(repo));
    }
    put_turns(&mut series, "mean", buckets::mean(&values));
    series.insert("count".to_owned(), Value::from(values.len()));
    series.insert("buckets".to_owned(), Value::Array(rows));

    Some(Value::Object(series))
}

/// Turns per merged PR, over every repo then per repo, and per ended workspace. A workspace's turns have no repo.
fn turns(
    all: &[(String, Arc<WsPart>)],
    deps: &Deps,
    merged: &[MergedPr<'_>],
    window: Window<'_>,
) -> Vec<Value> {
    let (from, now) = window.range;
    let within = |at: f64| at >= from && at <= now;
    let prs: Vec<Took<'_>> = merged
        .iter()
        .filter(|pr| within(pr.at))
        .map(|pr| Took {
            at: pr.at,
            repo: Some(pr.repo),
            turns: pr.turns,
        })
        .collect();
    let workspaces: Vec<Took<'_>> = all
        .iter()
        .filter(|(ws, _)| !deps.lists(ws))
        .filter_map(|(_, part)| {
            let turns = part
                .prs
                .turn_count()
                .to_f64()
                .filter(|turns| *turns > 0.0)?;
            Some(Took {
                at: part.last_at.filter(|at| within(*at))?,
                repo: None,
                turns,
            })
        })
        .collect();
    let repos: BTreeSet<&str> = prs.iter().filter_map(|one| one.repo).collect();

    std::iter::once(None)
        .chain(repos.into_iter().map(Some))
        .filter_map(|repo| turns_series("pr", repo, &prs, window))
        .chain(turns_series("workspace", None, &workspaces, window))
        .collect()
}

/// The trends of the window from `since`: none for all time. A workspace `deps` lists has not ended.
pub(crate) fn view(
    all: &[(String, Arc<WsPart>)],
    deps: &Deps,
    merged: &[MergedPr<'_>],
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
    let repos: BTreeSet<&str> = ended
        .iter()
        .flat_map(|ws| ws.repos.keys().copied())
        .collect();
    let window = Window {
        range: (from, now),
        size,
        offset,
    };
    let series = (!ended.is_empty())
        .then(|| std::iter::once(None).chain(repos.into_iter().map(Some)))
        .into_iter()
        .flatten()
        .flat_map(|repo| METRICS.into_iter().map(move |metric| (metric, repo)))
        .map(|(metric, repo)| one_series(metric, repo, &ended, window))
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
    let reach = reach_series(all, deps, window);
    if !reach.is_empty() {
        view.insert("reach".to_owned(), Value::Array(reach));
    }
    view.insert(
        "turns".to_owned(),
        Value::Array(turns(all, deps, merged, window)),
    );
    Value::Object(view)
}
