use ob_gui_api::{Resource, SERIES_COUNT, Token};
use ob_proto::gui::Figure;
use ob_proto::gui::checks::{Split, Spread, TargetSeries, Trends};
use ob_table::duration_text;

use crate::chart::{Bucket, Graph, Marks, line, stacked, ticks};
use crate::key::plain;
use crate::perf_history::age;
use crate::perf_usage::size;

/// What the stacked graphs' bars are split by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SplitBy {
    #[default]
    Kind,
    Workspace,
}

impl SplitBy {
    pub(crate) const ALL: [Self; 2] = [Self::Kind, Self::Workspace];

    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Kind => Self::Workspace,
            Self::Workspace => Self::Kind,
        }
    }

    fn of(self, found: &Trends) -> &[Split] {
        match self {
            Self::Kind => &found.by_kind,
            Self::Workspace => &found.by_workspace,
        }
    }
}

/// One group of the stacked graphs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegendEntry {
    pub label: String,
    pub token: Token,
}

/// The group past the named ones sums the rest, and takes no series colour.
fn colour(at: usize) -> Token {
    u8::try_from(at)
        .ok()
        .filter(|at| *at < SERIES_COUNT)
        .map_or(Token::InkMuted, Token::Series)
}

struct Plot<'a> {
    name: &'static str,
    resource: Option<Resource>,
    series: &'a [Option<Figure>],
    /// Each group's name and part of `series`; empty draws a line.
    parts: Vec<(String, &'a [Figure])>,
    show: fn(f64) -> String,
}

fn cores(value: f64) -> String {
    format!("{value:.1} cores")
}

fn bytes(value: f64) -> String {
    size(value / 1024.0)
}

fn percent(value: f64) -> String {
    format!("{value:.0}%")
}

fn count(value: f64) -> String {
    format!("{value:.1}")
}

fn millis(value: f64) -> String {
    duration_text(format!("{value:.0}").parse().unwrap_or(0))
}

fn plots(found: &Trends, by: SplitBy) -> Vec<Plot<'_>> {
    let groups = by.of(found);
    // no reading, no graph
    let gpu = found.gpu.iter().any(Option::is_some).then(|| Plot {
        name: "GPU",
        resource: Some(Resource::Gpu),
        series: &found.gpu,
        parts: groups
            .iter()
            .map(|group| (plain(&group.label), group.gpu.as_slice()))
            .collect(),
        show: percent,
    });
    let usage = [
        Plot {
            name: "CPU",
            resource: Some(Resource::Cpu),
            series: &found.cpu,
            parts: groups
                .iter()
                .map(|group| (plain(&group.label), group.cpu.as_slice()))
                .collect(),
            show: cores,
        },
        Plot {
            name: "Memory",
            resource: Some(Resource::Memory),
            series: &found.memory,
            parts: Vec::new(),
            show: bytes,
        },
    ];
    let queue = [
        Plot {
            name: "Queue depth",
            resource: None,
            series: &found.waiting,
            parts: groups
                .iter()
                .map(|group| (plain(&group.label), group.waiting.as_slice()))
                .collect(),
            show: count,
        },
        Plot {
            name: "Run time",
            resource: None,
            series: &found.run_ms,
            parts: Vec::new(),
            show: millis,
        },
    ];

    usage.into_iter().chain(gpu).chain(queue).collect()
}

pub(crate) fn graphs(found: &Trends, by: SplitBy) -> Vec<Graph> {
    drawn((found.from, found.to), plots(found, by))
}

/// The picked target's own graphs.
pub(crate) fn target_graphs(found: &TargetSeries) -> Vec<Graph> {
    let plot = |name, series, show: fn(f64) -> String| Plot {
        name,
        resource: None,
        series,
        parts: Vec::new(),
        show,
    };
    let plots = [
        plot("Run time", found.run_ms.as_slice(), millis),
        plot("Failure rate", &found.failed, percent),
        plot("Runs", &found.runs, count),
        plot("Tests", &found.tests, count),
    ];

    drawn((found.from, found.to), plots)
}

/// The picked command's run times over the window, their spread and the load they ran under.
pub(crate) fn spread_graphs(found: &Spread) -> Vec<Graph> {
    let plot = |name, series, show: fn(f64) -> String| Plot {
        name,
        resource: None,
        series,
        parts: Vec::new(),
        show,
    };
    let span = (found.from, found.to);
    let [mean, p90, load] = [
        plot("Mean run", found.mean_ms.as_slice(), millis),
        plot("p90 run", &found.p90_ms, millis),
        plot("Load", &found.load, percent),
    ]
    .map(|plot| graph(span, plot));

    vec![mean, p90, load, histogram(found)]
}

fn runs_count(value: f64) -> String {
    format!("{value:.0}")
}

/// Runs by how long they took, one bar a bin.
fn histogram(found: &Spread) -> Graph {
    let highest = found.bins.iter().map(|bin| bin.runs).max().unwrap_or(0);
    let total: u64 = found.bins.iter().map(|bin| u64::from(bin.runs)).sum();
    let top = f64::from(highest.max(1));
    let values = found
        .bins
        .iter()
        .map(|bin| Some(f64::from(bin.runs)))
        .collect();

    Graph {
        name: "Spread".into(),
        resource: None,
        latest: format!("{total} runs"),
        summary: found
            .bins
            .iter()
            .filter(|bin| bin.runs > 0)
            .map(|bin| bin.label.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        levels: Vec::new(),
        ticks: ticks(top, runs_count),
        buckets: found
            .bins
            .iter()
            .map(|bin| Bucket {
                tick: bin.label.clone(),
                title: bin.label.clone(),
            })
            .collect(),
        marks: Marks::Bars,
        series: stacked(
            vec![("runs".to_owned(), Token::Series(0), values)],
            found.bins.len(),
            top,
            runs_count,
        ),
    }
}

fn drawn<'a>(span: (i64, i64), plots: impl IntoIterator<Item = Plot<'a>>) -> Vec<Graph> {
    plots.into_iter().map(|plot| graph(span, plot)).collect()
}

/// The split's groups.
pub(crate) fn legend(found: &Trends, by: SplitBy) -> Vec<LegendEntry> {
    by.of(found)
        .iter()
        .enumerate()
        .map(|(at, group)| LegendEntry {
            label: plain(&group.label),
            token: colour(at),
        })
        .collect()
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "epoch milliseconds keep their whole part in f64"
)]
fn graph((from, to): (i64, i64), plot: Plot<'_>) -> Graph {
    let Plot {
        name,
        resource,
        series,
        parts,
        show,
    } = plot;
    let values = || series.iter().flatten().map(|value| value.get());
    let highest = values().fold(0.0, f64::max);
    let top = if highest > 0.0 { highest } else { 1.0 };
    let samples = series.len();
    let count = values().count() as f64;
    let shown = series.iter().rev().flatten().next().copied();
    let summary = if count > 0.0 {
        let average = values().sum::<f64>() / count;

        format!("avg {}  max {}", show(average), show(highest))
    } else {
        "No data".to_owned()
    };
    let stacks = !parts.is_empty();
    let buckets = series
        .iter()
        .enumerate()
        .map(|(at, total)| {
            let share = (at as f64 + 0.5) / samples as f64;
            let middle = to.saturating_sub(from) as f64 * share;
            let ago = age(to, from.saturating_add(middle as i64));

            let title = total.filter(|_| stacks).map_or_else(
                || format!("{ago} ago"),
                |total| format!("{ago} ago  \u{b7}  {}", show(total.get())),
            );

            Bucket { title, tick: ago }
        })
        .collect();
    let (marks, series) = if parts.is_empty() {
        let token = resource.map_or(Token::Series(0), Resource::token);
        let values = series.iter().map(|value| value.map(Figure::get));

        (Marks::Lines, vec![line(name, token, values, top, show)])
    } else {
        let groups = parts
            .into_iter()
            .enumerate()
            .map(|(group, (label, part))| {
                // a bucket with no total was not measured, whatever its parts read
                let values = series
                    .iter()
                    .enumerate()
                    .map(|(at, total)| total.map(|_| part.get(at).map_or(0.0, |value| value.get())))
                    .collect();

                (label, colour(group), values)
            })
            .collect();

        (Marks::Bars, stacked(groups, samples, top, show))
    };

    Graph {
        name: name.into(),
        resource,
        latest: shown.map_or_else(|| "-".to_owned(), |value| show(value.get())),
        summary,
        levels: Vec::new(),
        ticks: ticks(top, show),
        buckets,
        marks,
        series,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn trends() -> Trends {
        let series =
            |values: [Option<f64>; 2]| values.map(|value| value.map(Figure::from)).to_vec();

        Trends {
            from: 0,
            to: 240_000,
            cpu: series([Some(1.0), Some(3.0)]),
            memory: series([Some(2_147_483_648.0), None]),
            gpu: series([None, None]),
            waiting: series([None, None]),
            run_ms: series([Some(95_000.0), Some(5_000.0)]),
            by_kind: Vec::new(),
            by_workspace: Vec::new(),
        }
    }

    #[test]
    fn only_the_cpu_and_memory_trends_are_tagged_with_a_resource() {
        let tags = |found: &Trends| {
            graphs(found, SplitBy::Kind)
                .into_iter()
                .map(|graph| graph.resource)
                .collect::<Vec<_>>()
        };
        let read = Trends {
            gpu: vec![Some(Figure::from(38.0)), None],
            ..trends()
        };

        assert_eq!(
            tags(&trends()),
            [Some(Resource::Cpu), Some(Resource::Memory), None, None]
        );
        assert_eq!(
            tags(&read),
            [
                Some(Resource::Cpu),
                Some(Resource::Memory),
                Some(Resource::Gpu),
                None,
                None
            ]
        );
    }

    #[test]
    fn each_graph_says_its_last_value_and_its_window_figures() {
        let shown: Vec<_> = graphs(&trends(), SplitBy::Kind)
            .into_iter()
            .map(|graph| (graph.latest, graph.summary))
            .collect();
        let text = |latest: &str, summary: &str| (latest.to_owned(), summary.to_owned());

        assert_eq!(
            shown,
            [
                text("3.0 cores", "avg 2.0 cores  max 3.0 cores"),
                text("2.0G", "avg 2.0G  max 2.0G"),
                text("-", "No data"),
                text("5s", "avg 50s  max 1m35s"),
            ]
        );
    }

    fn split(label: &str, cpu: [f64; 2]) -> Split {
        Split {
            label: label.to_owned(),
            cpu: cpu.map(Figure::from).to_vec(),
            gpu: [0.0, 0.0].map(Figure::from).to_vec(),
            waiting: [0.0, 0.0].map(Figure::from).to_vec(),
        }
    }

    #[test]
    fn a_split_graph_stacks_its_groups_and_reads_each_of_a_bucket() {
        let found = Trends {
            by_workspace: vec![split("ws-a", [0.75, 2.0]), split("ws-b", [0.25, 1.0])],
            ..trends()
        };

        let [cpu, memory] = &graphs(&found, SplitBy::Workspace)[..2] else {
            panic!("a CPU and a memory graph");
        };
        let spans: Vec<(f32, f32, Token)> = cpu
            .series
            .iter()
            .flat_map(|series| {
                series
                    .points
                    .iter()
                    .flatten()
                    .map(|point| (point.from, point.up, series.token))
            })
            .collect();

        assert_eq!(
            spans,
            [
                (0.0, 0.25, Token::Series(0)),
                (0.0, 2.0 / 3.0, Token::Series(0)),
                (0.25, 1.0 / 3.0, Token::Series(1)),
                (2.0 / 3.0, 1.0, Token::Series(1)),
            ]
        );
        assert_eq!((cpu.marks, memory.marks), (Marks::Bars, Marks::Lines));
        assert_eq!(
            cpu.reading(0).map(|read| read.rows),
            Some(vec![
                (Token::Series(0), "ws-a", "0.8 cores"),
                (Token::Series(1), "ws-b", "0.2 cores"),
            ])
        );
    }

    #[test]
    fn a_measured_zero_is_read_and_an_idle_graph_stays_split() {
        let found = Trends {
            cpu: vec![None, None],
            waiting: vec![Some(Figure::from(0.0)); 2],
            by_workspace: vec![split("ws-a", [0.0, 0.0])],
            ..trends()
        };

        let queue = &graphs(&found, SplitBy::Workspace)[2];

        assert_eq!(
            (queue.marks, queue.reading(0).map(|read| read.rows)),
            (Marks::Bars, Some(vec![(Token::Series(0), "ws-a", "0.0")]))
        );
    }

    #[test]
    fn a_bucket_is_headed_by_how_long_ago_it_was() {
        let cpu = &graphs(&trends(), SplitBy::Kind)[0];

        assert_eq!(cpu.reading(0).map(|read| read.title), Some("3m ago"));
    }

    #[test]
    fn a_stacked_bucket_is_headed_by_its_total_too() {
        let found = Trends {
            by_workspace: vec![split("ws-a", [1.0, 3.0])],
            ..trends()
        };

        let cpu = &graphs(&found, SplitBy::Workspace)[0];

        assert_eq!(
            cpu.reading(0).map(|read| read.title),
            Some("3m ago  \u{b7}  1.0 cores")
        );
    }
}
