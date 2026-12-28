//! Check runs folded by what they targeted.

use std::collections::BTreeMap;

use ob_history::num::to_f64;
use ob_proto::gui::Figure;
use ob_proto::gui::checks::TargetSeries;
use ob_table::{Cell, Column, Kind, Outcome};

use crate::recent::millis;
use crate::{RECENT_WINDOW_MS, RecentCheck};

pub(crate) const BUCKETS: u32 = 24;
/// The targets a table lists, the most run first.
const SHOWN_TARGETS: usize = 200;

/// One run that reached a verdict.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sample {
    pub at: f64,
    pub ran: f64,
    pub failed: bool,
    pub tests: Option<f64>,
}

/// One target of one tool.
#[derive(Debug, Clone)]
pub(crate) struct TargetRow {
    pub tool: String,
    pub target: String,
    pub runs: u32,
    pub failed_percent: f64,
    pub mean_ms: f64,
    /// Mean run time of the window's newer half against its older one, in percent.
    pub change_percent: Option<f64>,
    pub last_ms: i64,
    pub last_failed: bool,
    pub series: TargetSeries,
}

pub(crate) fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (count, sum) = values.fold((0_u32, 0.0), |(count, sum), value| {
        (count.saturating_add(1), sum + value)
    });

    (count > 0).then(|| sum / f64::from(count))
}

fn percent_failed<'a>(samples: impl Iterator<Item = &'a Sample>) -> Option<f64> {
    mean(samples.map(|sample| if sample.failed { 100.0 } else { 0.0 }))
}

/// A run that never ran or was killed says nothing about its target.
pub(crate) fn sample(found: &RecentCheck) -> Option<Sample> {
    let record = &found.record;
    let failed = match found.outcome() {
        Outcome::Passed => false,
        Outcome::Failed | Outcome::TimedOut | Outcome::Stalled => true,
        Outcome::NeverRan
        | Outcome::Killed
        | Outcome::MissingTool
        | Outcome::Reused
        | Outcome::Replayed => return None,
    };
    let tests = record.counts.as_ref().and_then(|counts| {
        (counts.passed.is_some() || counts.failed.is_some()).then(|| {
            let total = counts
                .passed
                .unwrap_or(0)
                .saturating_add(counts.failed.unwrap_or(0));

            f64::from(u32::try_from(total).unwrap_or(u32::MAX))
        })
    });

    Some(Sample {
        at: to_f64(i64::try_from(record.at).unwrap_or(i64::MAX)),
        ran: to_f64(i64::try_from(millis(&record.run_ms)).unwrap_or(i64::MAX)),
        failed,
        tests,
    })
}

fn series(samples: &[Sample], from: f64, to: f64) -> TargetSeries {
    let width = ((to - from) / f64::from(BUCKETS)).max(1.0);
    let buckets: Vec<Vec<&Sample>> = (0..BUCKETS)
        .map(|at| {
            let low = width.mul_add(f64::from(at), from);
            let last = at.saturating_add(1) == BUCKETS;

            samples
                .iter()
                .filter(|sample| {
                    sample.at >= low && (sample.at < low + width || (last && sample.at <= to))
                })
                .collect()
        })
        .collect();
    let each = |value: &dyn Fn(&[&Sample]) -> Option<f64>| -> Vec<Option<Figure>> {
        buckets
            .iter()
            .map(|bucket| value(bucket).map(Figure::from))
            .collect()
    };

    TargetSeries {
        from: whole(from),
        to: whole(to),
        run_ms: each(&|bucket| mean(bucket.iter().map(|sample| sample.ran))),
        failed: each(&|bucket| percent_failed(bucket.iter().copied())),
        runs: each(&|bucket| {
            u32::try_from(bucket.len())
                .ok()
                .filter(|count| *count > 0)
                .map(f64::from)
        }),
        tests: each(&|bucket| mean(bucket.iter().filter_map(|sample| sample.tests))),
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "epoch milliseconds keep their whole part"
)]
pub(crate) const fn whole(value: f64) -> i64 {
    value as i64
}

fn row(tool: &str, target: &str, samples: &[Sample], from: f64, to: f64) -> Option<TargetRow> {
    let newest = samples
        .iter()
        .max_by(|first, second| first.at.total_cmp(&second.at))?;
    let middle = f64::midpoint(from, to);
    let half = |newer: bool| {
        mean(
            samples
                .iter()
                .filter(|sample| (sample.at >= middle) == newer)
                .map(|sample| sample.ran),
        )
    };

    Some(TargetRow {
        tool: tool.to_owned(),
        target: target.to_owned(),
        runs: u32::try_from(samples.len()).unwrap_or(u32::MAX),
        failed_percent: percent_failed(samples.iter())?,
        mean_ms: mean(samples.iter().map(|sample| sample.ran))?,
        change_percent: half(false)
            .zip(half(true))
            .filter(|(older, _)| *older > 0.0)
            .map(|(older, newer)| (newer - older) / older * 100.0),
        last_ms: whole(newest.at),
        last_failed: newest.failed,
        series: series(samples, from, to),
    })
}

/// A row for each tool and target the runs named, the most run first. A run naming several targets
/// counts for each, with its whole time and no tests. `since_ms` 0 means all of history.
#[must_use]
pub(crate) fn target_rows(found: &[RecentCheck], since_ms: i64, now_ms: i64) -> Vec<TargetRow> {
    let mut groups: BTreeMap<(&str, &str), Vec<Sample>> = BTreeMap::new();

    for run in found {
        let Some((tool, targets)) = run
            .record
            .tool
            .as_deref()
            .zip(run.record.targets.as_deref())
        else {
            continue;
        };
        let Some(sample) = sample(run) else {
            continue;
        };
        // one test total cannot be split between targets
        let sample = Sample {
            tests: sample.tests.filter(|_| targets.len() == 1),
            ..sample
        };
        for target in targets {
            groups.entry((tool, target)).or_default().push(sample);
        }
    }
    let to = to_f64(now_ms);
    let from = if since_ms > 0 {
        to_f64(since_ms)
    } else {
        groups
            .values()
            .flatten()
            .map(|sample| sample.at)
            .reduce(f64::min)
            .unwrap_or_else(|| to - to_f64(RECENT_WINDOW_MS))
    };
    let mut rows: Vec<TargetRow> = groups
        .iter()
        .filter_map(|((tool, target), samples)| row(tool, target, samples, from, to))
        .collect();

    rows.sort_by_key(|row| std::cmp::Reverse(row.runs));
    rows.truncate(SHOWN_TARGETS);

    rows
}

const fn column(
    label: &'static str,
    kind: Kind,
    value: fn(&TargetRow) -> Option<Cell>,
) -> Column<TargetRow> {
    Column {
        id: label,
        label,
        kind,
        starts_asc: false,
        value,
    }
}

#[must_use]
pub(crate) fn target_columns() -> [Column<TargetRow>; 7] {
    [
        column("target", Kind::Text, |row| {
            Some(Cell::Text(row.target.clone()))
        }),
        column("tool", Kind::Text, |row| Some(Cell::Text(row.tool.clone()))),
        column("runs", Kind::Number, |row| {
            Some(Cell::Number(i64::from(row.runs)))
        }),
        column("failed", Kind::Number, |row| {
            Some(Cell::Float(row.failed_percent))
        }),
        column("avg run", Kind::Number, |row| {
            Some(Cell::Float(row.mean_ms))
        }),
        column("change", Kind::Number, |row| {
            row.change_percent.map(Cell::Float)
        }),
        column("last", Kind::Number, |row| Some(Cell::Number(row.last_ms))),
    ]
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn run(at: u64, ran: u64, exit: i64, targets: &[&str]) -> RecentCheck {
        serde_json::from_value(json!({
            "ws": "w",
            "record": {
                "at": at, "repo": "r", "command": "cargo test", "cls": "test", "queuedMs": 0,
                "runMs": ran, "exit": exit, "tool": "cargo test", "targets": targets,
                "counts": { "passed": 4, "failed": 1 },
            },
        }))
        .unwrap()
    }

    #[test]
    fn each_target_holds_its_runs_failures_and_change() {
        let found = [
            run(100, 1_000, 0, &["a", "b"]),
            run(900, 3_000, 1, &["a"]),
            // gave up: no verdict on the target
            run(950, 9_000, 75, &["a"]),
        ];

        let rows: Vec<_> = target_rows(&found, 1, 1_001)
            .into_iter()
            .map(|row| {
                (
                    row.target,
                    row.runs,
                    row.failed_percent,
                    row.mean_ms,
                    row.change_percent,
                    row.last_failed,
                )
            })
            .collect();

        assert_eq!(
            rows,
            [
                ("a".to_owned(), 2, 50.0, 2_000.0, Some(200.0), true),
                ("b".to_owned(), 1, 0.0, 1_000.0, None, false),
            ]
        );
    }

    #[test]
    fn a_run_of_several_targets_gives_none_of_them_its_tests() {
        let rows = target_rows(&[run(100, 1_000, 0, &["a", "b"])], 1, 101);

        assert!(
            rows.iter()
                .all(|row| row.series.tests.iter().all(Option::is_none))
        );
    }

    #[test]
    fn a_series_puts_each_run_in_its_bucket() {
        let found = [run(0, 1_000, 0, &["a"]), run(2_400, 3_000, 1, &["a"])];
        let rows = target_rows(&found, 0, 2_400);
        let ends = |series: &[Option<Figure>]| {
            [series.first(), series.last()].map(|value| value.copied().flatten().map(Figure::get))
        };
        let series = &rows.first().unwrap().series;

        assert_eq!(
            [
                ends(&series.run_ms),
                ends(&series.failed),
                ends(&series.tests)
            ],
            [
                [Some(1_000.0), Some(3_000.0)],
                [Some(0.0), Some(100.0)],
                [Some(5.0), Some(5.0)],
            ]
        );
    }
}
