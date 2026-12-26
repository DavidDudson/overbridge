use ob_history::num::to_f64;
use ob_proto::gui::Figure;
use ob_proto::gui::checks::Trends;
use serde_json::Number;

use crate::{RECENT_WINDOW_MS, RecentCheck};

const BUCKETS: u32 = 48;

struct Run {
    queued: f64,
    start: f64,
    end: f64,
    cpu_ms: Option<f64>,
    peak: Option<f64>,
}

fn run_of(found: &RecentCheck) -> Run {
    let record = &found.record;
    let number = |value: &Number| value.as_f64().unwrap_or(0.0);
    let end = to_f64(i64::try_from(record.at).unwrap_or(i64::MAX));
    let start = end - number(&record.run_ms);

    Run {
        queued: start - number(&record.queued_ms),
        start,
        end,
        cpu_ms: record.cpu_ms.as_ref().and_then(Number::as_f64),
        peak: record.peak_bytes.as_ref().and_then(Number::as_f64),
    }
}

fn overlap(from: f64, to: f64, (low, high): (f64, f64)) -> f64 {
    (to.min(high) - from.max(low)).max(0.0)
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (count, sum) = values.fold((0_u32, 0.0), |(count, sum), value| {
        (count.saturating_add(1), sum + value)
    });

    (count > 0).then(|| sum / f64::from(count))
}

/// `since_ms` 0 means all of history, which starts at the first run queued.
#[must_use]
pub(crate) fn trends(found: &[RecentCheck], since_ms: i64, now_ms: i64) -> Trends {
    let runs: Vec<Run> = found.iter().map(run_of).collect();
    let to = to_f64(now_ms);
    let from = if since_ms > 0 {
        to_f64(since_ms)
    } else {
        runs.iter()
            .map(|run| run.queued)
            .reduce(f64::min)
            .unwrap_or_else(|| to - to_f64(RECENT_WINDOW_MS))
    };
    let width = ((to - from) / f64::from(BUCKETS)).max(1.0);
    let series = |value: &dyn Fn((f64, f64)) -> Option<f64>| -> Vec<Option<Figure>> {
        (0..BUCKETS)
            .map(|at| {
                let low = width.mul_add(f64::from(at), from);

                value((low, low + width)).map(Figure::from)
            })
            .collect()
    };

    Trends {
        from: ms(from),
        to: now_ms,
        cpu: series(&|bucket| {
            let busy = runs
                .iter()
                .filter(|run| overlap(run.start, run.end, bucket) > 0.0);
            let measured: Vec<f64> = busy
                .clone()
                .filter_map(|run| {
                    let share = overlap(run.start, run.end, bucket) / (run.end - run.start);

                    run.cpu_ms.map(|cpu| cpu * share)
                })
                .collect();
            let unknown = measured.is_empty() && (busy.count() > 0 || runs.is_empty());

            (!unknown).then(|| measured.iter().fold(0.0, |sum, cpu| sum + cpu) / width)
        }),
        memory: series(&|bucket| {
            runs.iter()
                .filter(|run| overlap(run.start, run.end, bucket) > 0.0)
                .filter_map(|run| run.peak)
                .reduce(f64::max)
        }),
        waiting: series(&|bucket| {
            (!runs.is_empty()).then(|| {
                runs.iter()
                    .map(|run| overlap(run.queued, run.start, bucket))
                    .sum::<f64>()
                    / width
            })
        }),
        run_ms: series(&|(low, high)| {
            mean(
                runs.iter()
                    .filter(|run| run.end > run.start && run.end > low && run.end <= high)
                    .map(|run| run.end - run.start),
            )
        }),
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "an epoch millisecond fits i64"
)]
const fn ms(value: f64) -> i64 {
    value as i64
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn run(at: u64, queued: u64, ran: u64, cpu: Option<u64>, peak: u64) -> RecentCheck {
        serde_json::from_value(json!({
            "ws": "ws",
            "record": {
                "at": at, "repo": "app", "command": "t", "cls": "test",
                "queuedMs": queued, "runMs": ran, "exit": 0,
                "cpuMs": cpu, "peakBytes": peak,
            },
        }))
        .unwrap()
    }

    fn head(series: &[Option<Figure>]) -> Vec<Option<f64>> {
        series
            .iter()
            .take(4)
            .map(|value| value.map(Figure::get))
            .collect()
    }

    #[test]
    fn each_bucket_holds_what_its_checks_used_and_waited() {
        let found = [
            run(4_000, 1_000, 2_000, Some(4_000), 100),
            run(3_000, 0, 1_000, None, 300),
            run(3_000, 0, 0, None, 0),
        ];

        let got = trends(&found, 1_000, 49_000);

        assert_eq!(
            [&got.cpu, &got.memory, &got.waiting, &got.run_ms].map(|series| head(series)),
            [
                vec![Some(0.0), Some(2.0), Some(2.0), Some(0.0)],
                vec![None, Some(300.0), Some(100.0), None],
                vec![Some(1.0), Some(0.0), Some(0.0), Some(0.0)],
                vec![None, Some(1_000.0), Some(2_000.0), None],
            ]
        );
    }

    #[test]
    fn a_bucket_of_unmeasured_checks_has_no_cpu_point() {
        let found = [
            run(2_000, 0, 1_000, None, 0),
            run(3_000, 0, 1_000, Some(500), 0),
        ];

        let got = trends(&found, 1_000, 49_000);

        assert_eq!(head(&got.cpu), [None, Some(0.5), Some(0.0), Some(0.0)]);
    }

    #[test]
    fn a_window_with_no_checks_has_no_points() {
        let got = trends(&[], 0, 90_000_000);

        assert_eq!(
            (
                got.from,
                got.cpu.iter().chain(&got.waiting).any(Option::is_some)
            ),
            (3_600_000, false)
        );
    }
}
