use std::collections::BTreeMap;

use ob_history::num::to_f64;
use ob_proto::gui::Figure;
use ob_proto::gui::checks::{Split, Trends};
use serde_json::Number;

use crate::{RECENT_WINDOW_MS, RecentCheck};

const BUCKETS: u32 = 48;
/// The groups a split names; the rest are summed into one more.
const NAMED: usize = 5;

struct Run<'a> {
    kind: &'a str,
    ws: &'a str,
    queued: f64,
    start: f64,
    end: f64,
    cpu_ms: Option<f64>,
    gpu_ms: Option<f64>,
    peak: Option<f64>,
}

fn run_of(found: &RecentCheck) -> Run<'_> {
    let record = &found.record;
    let number = |value: &Number| value.as_f64().unwrap_or(0.0);
    let end = to_f64(i64::try_from(record.at).unwrap_or(i64::MAX));
    let start = end - number(&record.run_ms);

    Run {
        kind: match record.cls.as_str() {
            "" => "other",
            cls => cls,
        },
        ws: &found.ws,
        queued: start - number(&record.queued_ms),
        start,
        end,
        cpu_ms: record.cpu_ms.as_ref().and_then(Number::as_f64),
        gpu_ms: record.gpu_ms.as_ref().and_then(Number::as_f64),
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

/// The bucket's share of a total the run spread evenly over its time; none for a run outside it.
fn share(run: &Run<'_>, total: Option<f64>, bucket: (f64, f64)) -> Option<f64> {
    let inside = overlap(run.start, run.end, bucket);

    total
        .filter(|_| inside > 0.0)
        .map(|total| total * inside / (run.end - run.start))
}

/// What `run` put into one bucket: cores busy, percent of a GPU busy and checks waiting.
fn parts(run: &Run<'_>, (low, high): (f64, f64)) -> [f64; 3] {
    let width = high - low;
    let used = |total| share(run, total, (low, high)).unwrap_or(0.0) / width;

    [
        used(run.cpu_ms),
        used(run.gpu_ms) * 100.0,
        overlap(run.queued, run.start, (low, high)) / width,
    ]
}

/// Groups ordered by the time their checks spent queued or running in the window.
fn split<'a>(
    runs: &'a [Run<'a>],
    buckets: &[(f64, f64)],
    window: (f64, f64),
    key: fn(&Run<'a>) -> &'a str,
) -> Vec<Split> {
    let groups = runs
        .iter()
        .filter(|run| overlap(run.queued, run.end, window) > 0.0)
        .fold(BTreeMap::<&str, Vec<&Run<'a>>>::new(), |mut groups, run| {
            groups.entry(key(run)).or_default().push(run);
            groups
        });
    let mut ranked: Vec<(f64, &str, Vec<&Run<'a>>)> = groups
        .into_iter()
        .map(|(label, runs)| {
            let time = runs
                .iter()
                .map(|run| overlap(run.queued, run.end, window))
                .sum();

            (time, label, runs)
        })
        .collect();
    ranked.sort_by(|left, right| right.0.total_cmp(&left.0));
    let sum = |label: String, members: &[&Run<'a>]| {
        let sums: Vec<[f64; 3]> = buckets
            .iter()
            .map(|bucket| {
                members.iter().map(|run| parts(run, *bucket)).fold(
                    [0.0; 3],
                    |[cpu, gpu, waiting], [one, two, three]| {
                        [cpu + one, gpu + two, waiting + three]
                    },
                )
            })
            .collect();
        let part =
            |of: fn([f64; 3]) -> f64| sums.iter().map(|&sum| Figure::from(of(sum))).collect();

        Split {
            label,
            cpu: part(|[cpu, _, _]| cpu),
            gpu: part(|[_, gpu, _]| gpu),
            waiting: part(|[_, _, waiting]| waiting),
        }
    };
    let (named, rest) = ranked.split_at(ranked.len().min(NAMED));
    let tail = (!rest.is_empty()).then(|| {
        let members: Vec<&Run<'a>> = rest.iter().flat_map(|group| group.2.clone()).collect();

        sum(format!("{} more", rest.len()), &members)
    });

    named
        .iter()
        .map(|(_, label, members)| sum((*label).to_owned(), members))
        .chain(tail)
        .collect()
}

/// `since_ms` 0 means all of history, which starts at the first run queued.
#[must_use]
pub(crate) fn trends(found: &[RecentCheck], since_ms: i64, now_ms: i64) -> Trends {
    let runs: Vec<Run<'_>> = found
        .iter()
        .filter(|row| row.reuse.is_none())
        .map(run_of)
        .collect();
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
    let buckets: Vec<(f64, f64)> = (0..BUCKETS)
        .map(|at| {
            let low = width.mul_add(f64::from(at), from);

            (low, low + width)
        })
        .collect();
    let series = |value: &dyn Fn((f64, f64)) -> Option<f64>| -> Vec<Option<Figure>> {
        buckets
            .iter()
            .map(|bucket| value(*bucket).map(Figure::from))
            .collect()
    };

    // what the runs used of one bucket; none where none that ran in it was measured
    let used = |bucket: (f64, f64), total: fn(&Run<'_>) -> Option<f64>| {
        let busy = runs
            .iter()
            .filter(|run| overlap(run.start, run.end, bucket) > 0.0);
        let measured: Vec<f64> = busy
            .clone()
            .filter_map(|run| share(run, total(run), bucket))
            .collect();
        let unknown = measured.is_empty() && (busy.count() > 0 || runs.is_empty());

        (!unknown).then(|| measured.iter().fold(0.0, |sum, one| sum + one) / width)
    };
    let gpu_read = runs.iter().any(|run| run.gpu_ms.is_some());

    Trends {
        from: ms(from),
        to: now_ms,
        cpu: series(&|bucket| used(bucket, |run| run.cpu_ms)),
        gpu: series(&|bucket| {
            used(bucket, |run| run.gpu_ms)
                .filter(|_| gpu_read)
                .map(|busy| busy * 100.0)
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
        by_kind: split(&runs, &buckets, (from, to), |run| run.kind),
        by_workspace: split(&runs, &buckets, (from, to), |run| run.ws),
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
    fn a_split_names_the_five_largest_groups_and_sums_the_rest() {
        let found: Vec<RecentCheck> = (1..=7_u64)
            .map(|at| {
                let mut one = run(1_000 + at * 100, 0, at * 100, Some(at * 1_000), 0);
                one.ws = format!("ws{at}");
                one
            })
            .collect();

        let got = trends(&found, 1_000, 49_000);
        let first: Vec<(&str, f64)> = got
            .by_workspace
            .iter()
            .map(|split| (split.label.as_str(), split.cpu[0].get()))
            .collect();

        assert_eq!(
            first,
            [
                ("ws7", 7.0),
                ("ws6", 6.0),
                ("ws5", 5.0),
                ("ws4", 4.0),
                ("ws3", 3.0),
                ("2 more", 3.0),
            ]
        );
        assert_eq!(
            (got.by_kind[0].label.as_str(), got.by_kind[0].cpu[0].get()),
            ("test", 28.0)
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
    fn gpu_time_reads_as_percent_of_a_gpu_and_no_reading_as_no_series() {
        let mut read = run(3_000, 0, 1_000, None, 0);
        read.record.gpu_ms = Some(250.into());
        let unread = run(2_000, 0, 1_000, Some(500), 0);

        let got = trends(&[unread.clone(), read], 1_000, 49_000);

        assert_eq!(head(&got.gpu), [None, Some(25.0), Some(0.0), Some(0.0)]);
        assert_eq!(got.by_kind[0].gpu[1], Figure::from(25.0));
        assert!(
            trends(&[unread], 1_000, 49_000)
                .gpu
                .iter()
                .all(Option::is_none)
        );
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
