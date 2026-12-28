//! Check runs folded by command: how long each usually takes, how widely that spreads, and the
//! load it ran under.

use std::collections::BTreeMap;

use ob_checkq::predict::close_key;
use ob_history::num::to_f64;
use ob_proto::gui::Figure;
use ob_proto::gui::checks::{Bin, Grouping, Spread};
use ob_table::{Cell, Column, Kind};

use crate::targets::{BUCKETS, Sample, mean, sample, whole};
use crate::{RECENT_WINDOW_MS, RecentCheck};

/// The groups a grouping lists, the most run first.
const SHOWN_GROUPS: usize = 200;
/// The upper edge of every bin but the last.
const BIN_EDGES_MS: [f64; 9] = [
    2_000.0,
    5_000.0,
    10_000.0,
    30_000.0,
    60_000.0,
    120_000.0,
    300_000.0,
    600_000.0,
    1_800_000.0,
];
/// Each bin's name.
const BINS: [&str; 10] = [
    "<2s", "2-5s", "5-10s", "10-30s", "30-60s", "1-2m", "2-5m", "5-10m", "10-30m", ">30m",
];

#[derive(Debug, Clone, Copy)]
struct Run {
    sample: Sample,
    load: Option<f64>,
}

/// One command, or commands alike, in one repo.
#[derive(Debug, Clone)]
pub(crate) struct CommandRow {
    pub grouping: Grouping,
    pub repo: String,
    pub command: String,
    pub runs: u32,
    pub failed_percent: f64,
    /// The figures of the passed runs; none when none passed.
    pub mean_ms: Option<f64>,
    pub p50_ms: Option<f64>,
    pub p90_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub load: Option<f64>,
    pub last_failed: bool,
    pub spread: Spread,
}

/// The nearest-rank percentile of `sorted`.
fn percentile(sorted: &[f64], percent: usize) -> Option<f64> {
    let rank = sorted.len().saturating_mul(percent).div_ceil(100);

    sorted.get(rank.saturating_sub(1)).copied()
}

fn sorted_times<'a>(runs: impl Iterator<Item = &'a Run>) -> Vec<f64> {
    let mut times: Vec<f64> = runs
        .filter(|run| !run.sample.failed)
        .map(|run| run.sample.ran)
        .collect();
    times.sort_by(f64::total_cmp);
    times
}

fn spread(runs: &[Run], from: f64, to: f64) -> Spread {
    let width = ((to - from) / f64::from(BUCKETS)).max(1.0);
    let buckets: Vec<Vec<&Run>> = (0..BUCKETS)
        .map(|at| {
            let low = width.mul_add(f64::from(at), from);
            let last = at.saturating_add(1) == BUCKETS;

            runs.iter()
                .filter(|run| {
                    run.sample.at >= low
                        && (run.sample.at < low + width || (last && run.sample.at <= to))
                })
                .collect()
        })
        .collect();
    let each = |value: &dyn Fn(&[&Run]) -> Option<f64>| -> Vec<Option<Figure>> {
        buckets
            .iter()
            .map(|bucket| value(bucket).map(Figure::from))
            .collect()
    };
    let times = sorted_times(runs.iter());

    Spread {
        from: whole(from),
        to: whole(to),
        mean_ms: each(&|bucket| mean(sorted_times(bucket.iter().copied()).into_iter())),
        p90_ms: each(&|bucket| percentile(&sorted_times(bucket.iter().copied()), 90)),
        load: each(&|bucket| mean(bucket.iter().filter_map(|run| run.load))),
        bins: BINS
            .iter()
            .enumerate()
            .map(|(at, label)| Bin {
                label: (*label).to_owned(),
                runs: u32::try_from(
                    times
                        .iter()
                        .filter(|ran| {
                            BIN_EDGES_MS.iter().take_while(|edge| *ran >= *edge).count() == at
                        })
                        .count(),
                )
                .unwrap_or(u32::MAX),
            })
            .collect(),
    }
}

fn row(
    (grouping, repo, command): &(Grouping, &str, String),
    runs: &[Run],
    from: f64,
    to: f64,
) -> Option<CommandRow> {
    let newest = runs
        .iter()
        .max_by(|first, second| first.sample.at.total_cmp(&second.sample.at))?;
    let times = sorted_times(runs.iter());

    Some(CommandRow {
        grouping: *grouping,
        repo: (*repo).to_owned(),
        command: command.clone(),
        runs: u32::try_from(runs.len()).unwrap_or(u32::MAX),
        failed_percent: mean(
            runs.iter()
                .map(|run| if run.sample.failed { 100.0 } else { 0.0 }),
        )?,
        mean_ms: mean(times.iter().copied()),
        p50_ms: percentile(&times, 50),
        p90_ms: percentile(&times, 90),
        p95_ms: percentile(&times, 95),
        load: mean(runs.iter().filter_map(|run| run.load)),
        last_failed: newest.sample.failed,
        spread: spread(runs, from, to),
    })
}

/// The names a run goes by under each grouping.
fn names(found: &RecentCheck) -> impl Iterator<Item = (Grouping, String)> {
    let record = &found.record;
    let exact = record.full.as_ref().unwrap_or(&record.command);
    let targets = record.tool.iter().flat_map(|tool| {
        record
            .targets
            .iter()
            .flatten()
            .map(move |target| (Grouping::Target, format!("{tool} {target}")))
    });

    [
        (Grouping::Exact, exact.clone()),
        (Grouping::Close, close_key(exact)),
    ]
    .into_iter()
    .chain(targets)
}

/// A row for each command of each grouping that reached a verdict. `since_ms` 0 means all of history.
#[must_use]
pub(crate) fn command_rows(found: &[RecentCheck], since_ms: i64, now_ms: i64) -> Vec<CommandRow> {
    let mut groups: BTreeMap<(Grouping, &str, String), Vec<Run>> = BTreeMap::new();

    for check in found {
        let Some(sample) = sample(check) else {
            continue;
        };
        let load = check
            .record
            .load_percent
            .as_ref()
            .and_then(serde_json::Number::as_f64);

        for (grouping, name) in names(check) {
            groups
                .entry((grouping, check.record.repo.as_str(), name))
                .or_default()
                .push(Run { sample, load });
        }
    }
    let to = to_f64(now_ms);
    let from = if since_ms > 0 {
        to_f64(since_ms)
    } else {
        groups
            .values()
            .flatten()
            .map(|run| run.sample.at)
            .reduce(f64::min)
            .unwrap_or_else(|| to - to_f64(RECENT_WINDOW_MS))
    };

    [Grouping::Exact, Grouping::Close, Grouping::Target]
        .into_iter()
        .flat_map(|grouping| {
            let mut most: Vec<_> = groups.iter().filter(|(key, _)| key.0 == grouping).collect();
            most.sort_by_key(|(_, runs)| std::cmp::Reverse(runs.len()));
            most.into_iter()
                .take(SHOWN_GROUPS)
                .filter_map(|(key, runs)| row(key, runs, from, to))
        })
        .collect()
}

fn column(
    label: &'static str,
    kind: Kind,
    value: fn(&CommandRow) -> Option<Cell>,
) -> Column<CommandRow> {
    Column {
        id: label,
        label,
        kind,
        starts_asc: kind == Kind::Text,
        value,
    }
}

#[must_use]
pub(crate) fn command_columns() -> [Column<CommandRow>; 9] {
    [
        column("repo", Kind::Text, |row| Some(Cell::Text(row.repo.clone()))),
        column("runs", Kind::Number, |row| {
            Some(Cell::Number(i64::from(row.runs)))
        }),
        column("failed", Kind::Number, |row| {
            Some(Cell::Float(row.failed_percent))
        }),
        column("mean", Kind::Number, |row| row.mean_ms.map(Cell::Float)),
        column("p50", Kind::Number, |row| row.p50_ms.map(Cell::Float)),
        column("p90", Kind::Number, |row| row.p90_ms.map(Cell::Float)),
        column("p95", Kind::Number, |row| row.p95_ms.map(Cell::Float)),
        column("load", Kind::Number, |row| row.load.map(Cell::Float)),
        column("command", Kind::Text, |row| {
            Some(Cell::Text(row.command.clone()))
        }),
    ]
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn run(at: u64, ran: u64, exit: i64, full: &str, load: u64) -> RecentCheck {
        serde_json::from_value(json!({
            "ws": "w",
            "record": {
                "at": at, "repo": "r", "command": "cargo test", "full": full, "cls": "test",
                "queuedMs": 0, "runMs": ran, "exit": exit, "tool": "cargo test", "targets": ["a"],
                "loadPercent": load,
            },
        }))
        .unwrap()
    }

    #[test]
    fn each_grouping_folds_the_passed_times_of_the_runs_it_names_alike() {
        let found: Vec<RecentCheck> = (1..=10)
            .map(|at| run(at, at * 1_000, 0, "cargo test -p a", 50))
            .chain([run(11, 90_000, 0, "cargo test -p a --locked", 70)])
            .chain([run(12, 100, 1, "cargo test -p a", 60)])
            .collect();

        let shown: Vec<_> = command_rows(&found, 0, 12)
            .into_iter()
            .map(|row| (row.grouping, row.command, row.runs, row.p50_ms, row.p90_ms))
            .collect();
        let of = |grouping, command: &str, runs, p50, p90| {
            (grouping, command.to_owned(), runs, Some(p50), Some(p90))
        };

        assert_eq!(
            shown,
            [
                of(Grouping::Exact, "cargo test -p a", 11, 5_000.0, 9_000.0),
                of(
                    Grouping::Exact,
                    "cargo test -p a --locked",
                    1,
                    90_000.0,
                    90_000.0
                ),
                of(Grouping::Close, "cargo test -p a", 12, 6_000.0, 10_000.0),
                of(Grouping::Target, "cargo test a", 12, 6_000.0, 10_000.0),
            ]
        );
    }

    #[test]
    fn passed_runs_fill_the_bins_by_their_time() {
        let found = [
            run(1, 1_000, 0, "x", 0),
            run(2, 45_000, 0, "x", 0),
            run(3, 9, 1, "x", 0),
        ];
        let bins: Vec<(String, u32)> = command_rows(&found, 0, 3)
            .remove(0)
            .spread
            .bins
            .into_iter()
            .filter(|bin| bin.runs > 0)
            .map(|bin| (bin.label, bin.runs))
            .collect();

        assert_eq!(bins, [("<2s".to_owned(), 1), ("30-60s".to_owned(), 1)]);
    }
}
