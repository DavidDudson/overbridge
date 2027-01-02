//! What obd spends: its routes' counts and times, its own CPU and memory, and the fold of both for the Perf view.

use std::collections::BTreeMap;

use ob_analytics::CallStat;
use ob_proto::gui::Figure;
use ob_proto::gui::perf::{MAX_ROWS, PerfDaemon, PerfStat, PerfTimed};
use serde::{Deserialize, Serialize};

/// The upper bounds of the time buckets, in ms; one more bucket holds what is slower.
const BOUNDS: [u64; 14] = [
    1, 2, 5, 10, 25, 50, 100, 250, 500, 1000, 2500, 5000, 10_000, 30_000,
];
/// Points of a series.
const POINTS: usize = 60;

/// The path words kept as they are. Any other segment is a name or an id, so it is never stored.
const WORDS: [&str; 117] = [
    "action",
    "agent",
    "analytics",
    "applogs",
    "apps",
    "apps-usage",
    "armadas",
    "artifacts",
    "attach",
    "automation",
    "automerge",
    "bash",
    "bindings",
    "button",
    "chat",
    "check",
    "checkout",
    "checks",
    "ci",
    "command",
    "commands",
    "components",
    "conditional",
    "config",
    "departures",
    "diagnostics",
    "diff",
    "diff-panel",
    "enabled",
    "ensure",
    "events",
    "expire",
    "feedback",
    "find",
    "finished",
    "finished-diff",
    "finished-turn",
    "finished-turns",
    "gh",
    "gui-chat",
    "gui-views",
    "held",
    "hello",
    "history",
    "inbox",
    "input",
    "invalidate",
    "keys",
    "labels",
    "landed",
    "local",
    "logs",
    "lsp",
    "lsps",
    "machine",
    "menu",
    "milestones",
    "perf",
    "pr",
    "pr-checks",
    "pr-context",
    "pr-diff",
    "pr-threads",
    "press",
    "prlist",
    "procs",
    "proposals",
    "providers",
    "prs",
    "publish",
    "query",
    "read",
    "reap",
    "reconcile",
    "refresh",
    "releases",
    "repl",
    "repos",
    "requests",
    "resize",
    "result",
    "review",
    "reviews",
    "rows",
    "runs",
    "screensaver",
    "session",
    "sessions",
    "settings",
    "sidebar",
    "signal",
    "silence",
    "spawn",
    "start",
    "stats",
    "status",
    "stop",
    "sweep",
    "targets",
    "tasks",
    "thread",
    "ticket",
    "tools",
    "top",
    "top-data",
    "turns",
    "usage",
    "v1",
    "view",
    "wake",
    "watch",
    "webhook",
    "webhooks",
    "work-index",
    "worklist",
    "workspace",
    "ws",
    "ws-checks",
];

/// Where a route holds a name (`{}`), which is never kept, even when it reads like a route word. The first
/// row that fits wins.
const NAMED: [&str; 6] = [
    "ws/{}",
    "chat/{}",
    "button/press/{}/{}/{}",
    "button/other/{}/{}/{}",
    "refresh/top/{}",
    "agent/ensure/{}",
];

/// The places of `parts` that hold a name.
fn names_in(parts: &[&str]) -> Vec<usize> {
    // `/session` is told by its whole shape: an id may read like `spawn` or `workspace`
    match parts {
        // these views take a word of ours; what any other view takes is a name
        ["session", "spawn"]
        | [
            "view",
            "checks" | "config" | "perf" | "prs" | "prlist" | "worklist",
            ..,
        ] => Vec::new(),
        ["session", "workspace", _, "reap"] => vec![2],
        ["session", _, ..] => vec![1],
        ["view", _, ..] => (2..parts.len()).collect(),
        _ => named_by_table(parts),
    }
}

fn named_by_table(parts: &[&str]) -> Vec<usize> {
    NAMED
        .iter()
        .find(|row| {
            row.split('/')
                .enumerate()
                .all(|(at, word)| word == "{}" || parts.get(at) == Some(&word))
        })
        .map_or_default(|row| {
            row.split('/')
                .enumerate()
                .filter(|(_, word)| *word == "{}")
                .map(|(at, _)| at)
                .collect()
        })
}

/// A path as its route: `GET /view/top/*`. A view's window (`24h`) stays.
#[must_use]
pub(crate) fn route_of(method: &str, path: &str) -> String {
    let raw: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let named = names_in(&raw);
    let parts: Vec<&str> = raw
        .iter()
        .enumerate()
        .map(|(at, &part)| {
            let known = !named.contains(&at)
                && (WORDS.contains(&part) || matches!(part, "1h" | "24h" | "7d" | "all"));
            if known { part } else { "*" }
        })
        .collect();

    format!("{method} /{}", parts.join("/"))
}

/// The runs of one route.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Tally {
    pub count: u64,
    pub errors: u64,
    pub ms: u64,
    pub max_ms: u64,
    /// One count per bound of [`BOUNDS`], and one past the last.
    pub buckets: Vec<u64>,
}

impl Tally {
    pub(crate) fn of(ms: u64, failed: bool) -> Self {
        let slot = BOUNDS.partition_point(|bound| *bound < ms);

        Self {
            count: 1,
            errors: u64::from(failed),
            ms,
            max_ms: ms,
            buckets: (0..=BOUNDS.len()).map(|at| u64::from(at == slot)).collect(),
        }
    }

    pub(crate) fn add(&mut self, other: &Self) {
        self.count = self.count.saturating_add(other.count);
        self.errors = self.errors.saturating_add(other.errors);
        self.ms = self.ms.saturating_add(other.ms);
        self.max_ms = self.max_ms.max(other.max_ms);
        self.buckets
            .resize(self.buckets.len().max(other.buckets.len()), 0);
        for (mine, theirs) in self.buckets.iter_mut().zip(&other.buckets) {
            *mine = mine.saturating_add(*theirs);
        }
    }

    /// The bound of the bucket the `percent`th run falls in, never past the slowest run.
    fn percentile(&self, percent: u64) -> u64 {
        let place = self.count.saturating_mul(percent).div_ceil(100);

        self.buckets
            .iter()
            .scan(0_u64, |seen, here| {
                *seen = seen.saturating_add(*here);
                Some(*seen)
            })
            .position(|seen| seen >= place)
            .and_then(|at| BOUNDS.get(at))
            .map_or(self.max_ms, |bound| (*bound).min(self.max_ms))
    }
}

/// One stored line: a route's runs since the line before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RouteLine {
    pub at: i64,
    pub route: String,
    #[serde(flatten)]
    pub tally: Tally,
}

/// One stored sample of obd's process.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Sample {
    pub at: i64,
    /// Percent of one core since the sample before.
    pub cpu_pct: f64,
    pub rss_bytes: u64,
    #[serde(default)]
    pub threads: Option<u64>,
    #[serde(default)]
    pub open_files: Option<u64>,
    pub uptime_ms: u64,
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "counts, times and sizes here are far below 2^53"
)]
const fn float(value: u64) -> f64 {
    value as f64
}

fn at_of(ms: i64) -> f64 {
    float(u64::try_from(ms).unwrap_or_default())
}

fn figure(value: u64) -> Figure {
    Figure::from(float(value))
}

fn count_of(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn busiest(mut rows: Vec<PerfTimed>) -> Vec<PerfTimed> {
    rows.sort_by(|left, right| {
        right
            .total_ms
            .get()
            .total_cmp(&left.total_ms.get())
            .then_with(|| left.name.cmp(&right.name))
    });
    rows.truncate(MAX_ROWS);

    rows
}

/// The routes of the lines at or after `since`, the most total time first.
#[must_use]
pub(crate) fn requests(lines: &[RouteLine], since: i64) -> Vec<PerfTimed> {
    let routes = lines.iter().filter(|line| line.at >= since).fold(
        BTreeMap::<&str, Tally>::new(),
        |mut all, line| {
            all.entry(&line.route).or_default().add(&line.tally);
            all
        },
    );

    busiest(
        routes
            .into_iter()
            .map(|(route, tally)| PerfTimed {
                name: route.to_owned(),
                count: count_of(tally.count),
                errors: count_of(tally.errors),
                total_ms: figure(tally.ms),
                avg_ms: Figure::from(float(tally.ms) / float(tally.count.max(1))),
                p50_ms: Some(figure(tally.percentile(50))),
                p95_ms: Some(figure(tally.percentile(95))),
                max_ms: figure(tally.max_ms),
            })
            .collect(),
    )
}

#[must_use]
pub(crate) fn commands(stats: Vec<CallStat>) -> Vec<PerfTimed> {
    busiest(
        stats
            .into_iter()
            .map(|stat| {
                let runs = u64::try_from(stat.count).unwrap_or_default().max(1);

                PerfTimed {
                    name: if stat.name.is_empty() {
                        "(no command)".to_owned()
                    } else {
                        stat.name
                    },
                    count: stat.count,
                    errors: stat.errors,
                    total_ms: Figure::from(stat.ms),
                    avg_ms: Figure::from(stat.ms / float(runs)),
                    p50_ms: stat.p50_ms.map(Figure::from),
                    p95_ms: stat.p95_ms.map(Figure::from),
                    max_ms: Figure::from(stat.max_ms),
                }
            })
            .collect(),
    )
}

fn stat(values: impl Iterator<Item = f64>) -> PerfStat {
    let mut sorted: Vec<f64> = values.collect();
    sorted.sort_by(f64::total_cmp);
    let place = sorted
        .len()
        .saturating_mul(95)
        .div_ceil(100)
        .saturating_sub(1);
    let total: f64 = sorted.iter().sum();
    let runs = u64::try_from(sorted.len()).unwrap_or(u64::MAX).max(1);

    PerfStat {
        avg: Figure::from(total / float(runs)),
        p95: Figure::from(sorted.get(place).copied().unwrap_or_default()),
        max: Figure::from(sorted.last().copied().unwrap_or_default()),
    }
}

/// The highest value of each of [`POINTS`] equal spans from `from` to `to`.
fn series(
    samples: &[Sample],
    (from, to): (i64, i64),
    value: impl Fn(&Sample) -> f64,
) -> Vec<Option<Figure>> {
    let points = i64::try_from(POINTS).unwrap_or(1);
    let span = to.saturating_sub(from).max(1);
    let mut out: Vec<Option<f64>> = vec![None; POINTS];
    for sample in samples {
        let at = sample
            .at
            .saturating_sub(from)
            .saturating_mul(points)
            .checked_div(span)
            .and_then(|at| usize::try_from(at).ok())
            .unwrap_or_default();
        if let Some(slot) = out.get_mut(at.min(POINTS.saturating_sub(1))) {
            let here = value(sample);
            *slot = Some(slot.map_or(here, |held| held.max(here)));
        }
    }

    out.into_iter().map(|held| held.map(Figure::from)).collect()
}

/// obd's process over the samples at or after `since`; none where there is no sample.
#[must_use]
pub(crate) fn daemon(samples: &[Sample], since: i64, now: i64) -> Option<PerfDaemon> {
    let kept: Vec<Sample> = samples
        .iter()
        .copied()
        .filter(|sample| sample.at >= since)
        .collect();
    let (first, last) = (kept.first()?, kept.last()?);
    let from = if since > 0 { since } else { first.at };
    let rss = |sample: &Sample| float(sample.rss_bytes);

    Some(PerfDaemon {
        samples: i64::try_from(kept.len()).unwrap_or(i64::MAX),
        from: Figure::from(at_of(from)),
        to: Figure::from(at_of(now)),
        cpu: series(&kept, (from, now), |sample| sample.cpu_pct),
        rss_bytes: series(&kept, (from, now), rss),
        cpu_stat: stat(kept.iter().map(|sample| sample.cpu_pct)),
        rss_stat: stat(kept.iter().map(rss)),
        last_cpu: Figure::from(last.cpu_pct),
        last_rss_bytes: figure(last.rss_bytes),
        threads: last.threads.map(count_of),
        open_files: last.open_files.map(count_of),
        uptime_ms: figure(last.uptime_ms),
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("/view/perf/24h", "GET /view/perf/24h")]
    #[case("/view/top/my-secret-ws", "GET /view/top/*")]
    #[case("/session/agent-w1/input", "GET /session/*/input")]
    #[case("/status", "GET /status")]
    fn a_route_keeps_no_name(#[case] path: &str, #[case] want: &str) {
        assert_eq!(route_of("GET", path), want);
    }

    #[test]
    fn a_served_route_keeps_its_own_words() {
        for path in [
            "/pr-context",
            "/pr-checks",
            "/ci/logs",
            "/view/finished-turns",
            "/view/config/gui-views",
            "/view/checks/repl/7d",
        ] {
            assert_eq!(route_of("GET", path), format!("GET {path}"));
        }
        assert_eq!(
            route_of("POST", "/ws/w1/spawn/agent"),
            "POST /ws/*/spawn/agent"
        );
    }

    #[test]
    fn a_name_that_reads_like_a_route_word_is_not_kept() {
        for (path, route) in [
            ("/session/status/input", "/session/*/input"),
            ("/session/spawn", "/session/spawn"),
            ("/session/spawn/input", "/session/*/input"),
            ("/session/workspace/input", "/session/*/input"),
            ("/lsp/diagnostics", "/lsp/diagnostics"),
            ("/view/finished-diff/review", "/view/finished-diff/*"),
            (
                "/session/workspace/review/reap",
                "/session/workspace/*/reap",
            ),
            ("/agent/ensure/review", "/agent/ensure/*"),
            ("/view/top/watch", "/view/top/*"),
            ("/view/turns/review", "/view/turns/*"),
            ("/view/providers/w1/review", "/view/providers/*/*"),
            ("/view/find/refresh", "/view/find/*"),
            ("/view/providers/w1/all", "/view/providers/*/*"),
            ("/view/perf/24h", "/view/perf/24h"),
            ("/button/press/w1/app/review", "/button/press/*/*/*"),
        ] {
            assert_eq!(route_of("POST", path), format!("POST {route}"));
        }
    }

    #[test]
    fn a_routes_lines_add_up_inside_the_window() {
        let line = |at, ms, failed| RouteLine {
            at,
            route: "GET /status".to_owned(),
            tally: Tally::of(ms, failed),
        };
        let lines = [line(1, 900, false), line(10, 3, false), line(11, 40, true)];

        let rows = requests(&lines, 10);

        assert_eq!(
            rows,
            [PerfTimed {
                name: "GET /status".to_owned(),
                count: 2,
                errors: 1,
                total_ms: Figure::from(43.0),
                avg_ms: Figure::from(21.5),
                p50_ms: Some(Figure::from(5.0)),
                p95_ms: Some(Figure::from(40.0)),
                max_ms: Figure::from(40.0),
            }]
        );
    }

    #[test]
    fn the_daemons_series_keeps_each_spans_peak() {
        let sample = |at, cpu_pct| Sample {
            at,
            cpu_pct,
            rss_bytes: 100,
            threads: Some(4),
            open_files: None,
            uptime_ms: 5,
        };

        let found = daemon(&[sample(0, 9.0), sample(10, 2.0), sample(11, 6.0)], 1, 601)
            .expect("two samples are in the window");

        assert_eq!(
            (found.samples, found.cpu[0], found.cpu[1], found.last_cpu),
            (
                2,
                Some(Figure::from(2.0)),
                Some(Figure::from(6.0)),
                Figure::from(6.0)
            )
        );
    }
}
