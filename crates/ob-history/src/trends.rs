//! Figures over time, for workspaces that have ended and PRs that merged.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use num_traits::ToPrimitive as _;
use serde_json::{Map, Value};

use crate::buckets::{self, Offset, Size};
use crate::deps::Deps;
use crate::loops::{self, FIX_STAGES};
use crate::num::{num, to_i64};
use crate::parts::WsPart;
use crate::prs::{self, MergedPr, PrRuns};
use crate::reach::Life;
use crate::stages::STAGE_ORDER;
use crate::time::parse_iso;

/// The figures graphed: the wire name and what one check adds to its workspace's total.
const METRICS: [Metric; 2] = [("run", |run, _| run), ("queue", |_, queued| queued)];

type Metric = (&'static str, fn(f64, f64) -> f64);

const PR_METRICS: [PrMetric; 3] = [
    ("runs", |pr| pr.runs),
    ("failed", |pr| pr.failed),
    ("reruns", |pr| pr.reruns),
];

type PrMetric = (&'static str, fn(&PrRuns<'_>) -> f64);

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
    let ended: Vec<&Life> = ended_lives(all, deps, window.range)
        .map(|(_, life)| life)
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

/// The overbridge name of one repo of a workspace's links.
fn repo_name(repo: &Value) -> Option<&str> {
    repo.get("repo")
        .or_else(|| repo.get("slug"))
        .and_then(Value::as_str)
}

fn linked_repos(links: &Value) -> impl Iterator<Item = &str> {
    links
        .get("repos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(repo_name)
}

/// The links of one repo alone.
fn only_repo(links: &Value, repo: &str) -> Value {
    let mut links = links.clone();
    if let Some(repos) = links.get_mut("repos").and_then(Value::as_array_mut) {
        repos.retain(|one| repo_name(one) == Some(repo));
    }

    links
}

/// The span of a cycle row that each graphed time is, and the instant that places it.
const CYCLES: [(&str, &str, &str); 3] = [
    ("toPr", "toPrMs", "prOpenedAt"),
    ("toMerge", "toMergeMs", "mergedAt"),
    ("total", "totalMs", "mergedAt"),
];

fn timed_series(
    (key, name): (&str, &str),
    repo: Option<&str>,
    points: &[(f64, f64)],
    window: Window<'_>,
) -> Value {
    let mut series = Map::new();
    series.insert(key.to_owned(), Value::from(name));
    if let Some(repo) = repo {
        series.insert("repo".to_owned(), Value::from(repo));
    }
    put_points(&mut series, points, window);

    Value::Object(series)
}

/// The cycle times that ended in the window, over every repo then per repo.
fn cycle_series(
    all: &[(String, Arc<WsPart>)],
    deps: &Deps,
    window: Window<'_>,
    all_time: bool,
) -> Vec<Value> {
    let (from, now) = window.range;
    let rows: Vec<(Option<&str>, Map<String, Value>)> = all
        .iter()
        .filter_map(|(ws, _)| deps.links.get(ws))
        .flat_map(|links| {
            let repos: BTreeSet<&str> = linked_repos(links).collect();
            let each = repos
                .into_iter()
                .filter_map(|repo| Some((Some(repo), prs::cycle(&only_repo(links, repo))?)));

            prs::cycle(links)
                .map(|row| (None, row))
                .into_iter()
                .chain(each)
        })
        .collect();
    let repos: BTreeSet<Option<&str>> = rows.iter().map(|(repo, _)| *repo).collect();
    let from = if all_time {
        rows.iter()
            .flat_map(|(_, row)| CYCLES.map(|(_, _, end)| parse_iso(row.get(end)?.as_str()?)))
            .flatten()
            .fold(from, f64::min)
    } else {
        from
    };
    let window = Window {
        range: (from, now),
        ..window
    };

    repos
        .into_iter()
        .flat_map(|repo| CYCLES.map(|cycle| (repo, cycle)))
        .filter_map(|(repo, (metric, span, end))| {
            let points: Vec<(f64, f64)> = rows
                .iter()
                .filter(|(of, _)| *of == repo)
                .filter_map(|(_, row)| {
                    let at = parse_iso(row.get(end)?.as_str()?)?;
                    Some((at, row.get(span)?.as_f64()?))
                })
                .filter(|(at, _)| *at >= from && *at <= now)
                .collect();

            (!points.is_empty()).then(|| timed_series(("metric", metric), repo, &points, window))
        })
        .collect()
}

/// The mean time each ended workspace spent in each stage, over every repo then per repo; a stage none spent time in has no series.
fn spent_series(all: &[(String, Arc<WsPart>)], deps: &Deps, window: Window<'_>) -> Vec<Value> {
    let ended: Vec<(&Life, BTreeSet<&str>)> = ended_lives(all, deps, window.range)
        .map(|(ws, life)| {
            let repos = deps.links.get(ws).into_iter().flat_map(linked_repos);

            (life, repos.collect())
        })
        .filter(|(life, _): &(&Life, _)| {
            (0..STAGE_ORDER.len()).any(|stage| life.spent(stage) > 0.0)
        })
        .collect();
    let repos: BTreeSet<&str> = ended
        .iter()
        .flat_map(|(_, repos)| repos.iter().copied())
        .collect();

    std::iter::once(None)
        .chain(repos.into_iter().map(Some))
        .flat_map(|repo| {
            STAGE_ORDER
                .iter()
                .enumerate()
                .map(move |stage| (repo, stage))
        })
        .filter_map(|(repo, (stage, name))| {
            let points: Vec<(f64, f64)> = ended
                .iter()
                .filter(|(_, repos)| repo.is_none_or(|repo| repos.contains(repo)))
                .map(|(life, _)| (life.end(), life.spent(stage)))
                .collect();

            points
                .iter()
                .any(|(_, ms)| *ms > 0.0)
                .then(|| timed_series(("stage", name), repo, &points, window))
        })
        .collect()
}

/// Each workspace life that ended in the window, with its workspace.
fn ended_lives<'a>(
    all: &'a [(String, Arc<WsPart>)],
    deps: &'a Deps,
    (from, now): (f64, f64),
) -> impl Iterator<Item = (&'a str, &'a Life)> {
    all.iter()
        .flat_map(|(ws, part)| {
            let listed = deps.lists(ws);
            part.lives
                .iter()
                .filter(move |life| life.removed() || !listed)
                .map(move |life| (ws.as_str(), life))
        })
        .filter(move |(_, life)| life.end() >= from && life.end() <= now)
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

/// One series of counts over `(at, value)` points, named by `key`.
fn count_series(
    (key, name): (&str, &str),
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
            put_turns(&mut row, "mean", bucket.mean);
            put_turns(&mut row, "median", bucket.median);
            row.insert("count".to_owned(), Value::from(bucket.count));
            Value::Object(row)
        })
        .collect();
    let mut series = Map::new();
    series.insert(key.to_owned(), Value::from(name));
    if let Some(repo) = repo {
        series.insert("repo".to_owned(), Value::from(repo));
    }
    put_turns(&mut series, "mean", buckets::mean(&values));
    series.insert("count".to_owned(), Value::from(values.len()));
    series.insert("buckets".to_owned(), Value::Array(rows));

    Value::Object(series)
}

/// The turns series of `per` over every repo, or one.
fn turns_series(
    per: &str,
    repo: Option<&str>,
    took: &[Took<'_>],
    window: Window<'_>,
) -> Option<Value> {
    let points: Vec<(f64, f64)> = took
        .iter()
        .filter(|one| repo.is_none() || one.repo == repo)
        .map(|one| (one.at, one.turns))
        .collect();

    (!points.is_empty()).then(|| count_series(("per", per), repo, &points, window))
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

/// The loops of one merged PR or finished workspace, at when it merged or ended.
struct Looped<'a> {
    at: f64,
    repo: Option<&'a str>,
    loops: [f64; FIX_STAGES.len()],
}

fn hundredths(value: f64) -> Value {
    num((value * 100.0).round() / 100.0)
}

/// Every merged PR of the window once, though several workspaces may link it: a review's holds it too.
fn merged_prs<'a>(
    all: &'a [(String, Arc<WsPart>)],
    deps: &'a Deps,
    (from, now): (f64, f64),
) -> Vec<Looped<'a>> {
    let found = all
        .iter()
        .filter(|(_, part)| part.prs.loops.staged)
        .filter_map(|(ws, part)| Some(prs::merged(deps.links.get(ws)?, &part.prs.loops)))
        .flatten()
        .filter(|pr| pr.at >= from && pr.at <= now)
        .fold(
            BTreeMap::new(),
            |mut found: BTreeMap<(&str, u64), Looped<'_>>, pr| {
                let one = found.entry((pr.repo, pr.number)).or_insert_with(|| Looped {
                    at: pr.at,
                    repo: Some(pr.repo),
                    loops: [0.0; FIX_STAGES.len()],
                });
                for (sum, count) in one.loops.iter_mut().zip(pr.loops) {
                    *sum += count;
                }
                found
            },
        );

    found.into_values().collect()
}

fn finished<'a>(
    all: &'a [(String, Arc<WsPart>)],
    deps: &Deps,
    (from, now): (f64, f64),
) -> Vec<Looped<'a>> {
    all.iter()
        .filter(|(ws, part)| !deps.lists(ws) && part.prs.loops.staged)
        .filter_map(|(_, part)| {
            Some(Looped {
                at: part.last_at?,
                repo: None,
                loops: loops::tally(&part.prs.loops.all),
            })
        })
        .filter(|one| one.at >= from && one.at <= now)
        .collect()
}

/// The average loops per `per`, bucket by bucket, over every repo or one.
fn loop_series(
    per: &str,
    repo: Option<&str>,
    found: &[Looped<'_>],
    Window {
        range,
        size,
        offset,
    }: Window<'_>,
) -> Option<Value> {
    let shown: Vec<&Looped<'_>> = found
        .iter()
        .filter(|one| repo.is_none_or(|repo| one.repo == Some(repo)))
        .collect();
    let bucketed = |pick: &dyn Fn(&Looped<'_>) -> f64| {
        let points: Vec<(f64, f64)> = shown.iter().map(|one| (one.at, pick(one))).collect();
        buckets::buckets(&points, range, size, offset)
    };
    let kinds: Vec<_> = (0..FIX_STAGES.len())
        .map(|kind| bucketed(&|one| one.loops.get(kind).copied().unwrap_or(0.0)))
        .collect();
    let total = |one: &Looped<'_>| one.loops.iter().sum::<f64>();
    let rows = bucketed(&total)
        .into_iter()
        .enumerate()
        .map(|(at, bucket)| {
            let mut row = Map::new();
            row.insert("startMs".to_owned(), num(bucket.start_ms));
            row.insert("label".to_owned(), Value::from(label(bucket.wall_ms, size)));
            if let Some(mean) = bucket.mean {
                row.insert("mean".to_owned(), hundredths(mean));
            }
            row.insert("count".to_owned(), Value::from(bucket.count));
            let by_kind = kinds
                .iter()
                .map(|kind| hundredths(kind.get(at).and_then(|one| one.mean).unwrap_or(0.0)));
            row.insert("byKind".to_owned(), Value::Array(by_kind.collect()));
            Value::Object(row)
        })
        .collect();
    let values: Vec<f64> = shown.iter().map(|one| total(one)).collect();
    let mean = buckets::mean(&values)?;
    let mut series = Map::new();
    series.insert("per".to_owned(), Value::from(per));
    if let Some(repo) = repo {
        series.insert("repo".to_owned(), Value::from(repo));
    }
    series.insert("mean".to_owned(), hundredths(mean));
    series.insert("count".to_owned(), Value::from(values.len()));
    series.insert("buckets".to_owned(), Value::Array(rows));
    Some(Value::Object(series))
}

/// Per merged PR over every repo, per finished workspace, then per merged PR of each repo.
fn loop_view(all: &[(String, Arc<WsPart>)], deps: &Deps, window: Window<'_>) -> Vec<Value> {
    let merged = merged_prs(all, deps, window.range);
    let ended = finished(all, deps, window.range);
    let repos: BTreeSet<&str> = merged.iter().filter_map(|one| one.repo).collect();

    [("pr", None, &merged), ("workspace", None, &ended)]
        .into_iter()
        .chain(repos.into_iter().map(|repo| ("pr", Some(repo), &merged)))
        .filter_map(|(per, repo, found)| loop_series(per, repo, found, window))
        .collect()
}

/// The PRs merged in the window, one each however many workspaces link it.
fn run_prs<'a>(
    all: &'a [(String, Arc<WsPart>)],
    deps: &'a Deps,
    (from, now): (f64, f64),
) -> Vec<PrRuns<'a>> {
    all.iter()
        .filter(|(ws, _)| !ws.starts_with("review-"))
        .filter_map(|(ws, part)| Some(prs::merged_runs(&part.prs, deps.links.get(ws)?)))
        .flatten()
        .filter(|pr| pr.at >= from && pr.at <= now)
        .fold(BTreeMap::new(), |mut found, pr| {
            found
                .entry(pr.key)
                .and_modify(|sum: &mut PrRuns<'_>| {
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
fn pr_series(merged: &[PrRuns<'_>], window: Window<'_>) -> Vec<Value> {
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
            count_series(("metric", name), repo, &points, window)
        })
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
    let loops = loop_view(all, deps, window);
    if !loops.is_empty() {
        view.insert("loops".to_owned(), Value::Array(loops));
    }
    let reach = reach_series(all, deps, window);
    if !reach.is_empty() {
        view.insert("reach".to_owned(), Value::Array(reach));
    }
    for (key, found) in [
        ("cycles", cycle_series(all, deps, window, since.is_none())),
        ("spent", spent_series(all, deps, window)),
    ] {
        if !found.is_empty() {
            view.insert(key.to_owned(), Value::Array(found));
        }
    }
    view.insert(
        "turns".to_owned(),
        Value::Array(turns(all, deps, merged, window)),
    );
    let prs = pr_series(&run_prs(all, deps, (from, now)), window);
    if !prs.is_empty() {
        view.insert("prs".to_owned(), Value::Array(prs));
    }
    Value::Object(view)
}
