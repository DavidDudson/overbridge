use ob_gui_api::{Resource, SERIES_COUNT, Token};
use ob_proto::gui::Figure;
use ob_proto::gui::checks::{Split, Spread, TargetSeries, Trends};
use ob_table::duration_text;

use crate::key::plain;
use crate::perf_history::age;
use crate::perf_machine::{Bar, Graph, Hovered, runs};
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

/// One group of the stacked graphs, with its value in the hovered bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegendEntry {
    pub label: String,
    pub token: Token,
    pub value: Option<String>,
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
    /// Each group's part of `series`; empty draws a line.
    parts: Vec<&'a [Figure]>,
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

fn plots(found: &Trends, by: SplitBy) -> [Plot<'_>; 4] {
    let groups = by.of(found);

    [
        Plot {
            name: "CPU",
            resource: Some(Resource::Cpu),
            series: &found.cpu,
            parts: groups.iter().map(|group| group.cpu.as_slice()).collect(),
            show: cores,
        },
        Plot {
            name: "Memory",
            resource: Some(Resource::Memory),
            series: &found.memory,
            parts: Vec::new(),
            show: bytes,
        },
        Plot {
            name: "Queue depth",
            resource: None,
            series: &found.waiting,
            parts: groups
                .iter()
                .map(|group| group.waiting.as_slice())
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
    ]
}

fn picked(plot: &Plot<'_>, at: Option<usize>, hovered: Hovered) -> Option<usize> {
    hovered
        .filter(|(graph, sample)| Some(*graph) == at && *sample < plot.series.len())
        .map(|(_, sample)| sample)
}

pub(crate) fn graphs(found: &Trends, by: SplitBy, hovered: Hovered) -> [Graph; 4] {
    drawn((found.from, found.to), plots(found, by), hovered)
}

/// The picked target's own graphs.
pub(crate) fn target_graphs(found: &TargetSeries, hovered: Hovered) -> [Graph; 4] {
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

    drawn((found.from, found.to), plots, hovered)
}

/// The picked command's run times over the window, their spread and the load they ran under.
pub(crate) fn spread_graphs(found: &Spread, hovered: Hovered) -> [Graph; 4] {
    let plot = |name, series, show: fn(f64) -> String| Plot {
        name,
        resource: None,
        series,
        parts: Vec::new(),
        show,
    };
    let mut places = 0_usize..;
    let span = (found.from, found.to);
    let [mean, p90, load] = [
        plot("Mean run", found.mean_ms.as_slice(), millis),
        plot("p90 run", &found.p90_ms, millis),
        plot("Load", &found.load, percent),
    ]
    .map(|plot| {
        let picked = picked(&plot, places.next(), hovered);

        graph(span, &plot, picked)
    });

    [mean, p90, load, histogram(found, hovered)]
}

/// Runs by how long they took, one bar a bin; hovering one names its span.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a screen position needs no more than f32"
)]
fn histogram(found: &Spread, hovered: Hovered) -> Graph {
    const PLACE: usize = 3;
    let samples = found.bins.len();
    let highest = found.bins.iter().map(|bin| bin.runs).max().unwrap_or(0);
    let total: u64 = found.bins.iter().map(|bin| u64::from(bin.runs)).sum();
    let picked = hovered
        .filter(|(graph, sample)| *graph == PLACE && *sample < samples)
        .map(|(_, sample)| sample);
    let shown = picked.and_then(|at| found.bins.get(at));

    Graph {
        name: "Spread".into(),
        resource: None,
        latest: format!("{} runs", shown.map_or(total, |bin| u64::from(bin.runs))),
        ago: shown.map(|bin| bin.label.clone()),
        cursor: picked.map(|at| (at as f32 + 0.5) / samples as f32),
        samples,
        summary: found
            .bins
            .iter()
            .filter(|bin| bin.runs > 0)
            .map(|bin| bin.label.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        top: highest.to_string(),
        levels: Vec::new(),
        runs: Vec::new(),
        median: Vec::new(),
        split: true,
        bars: found
            .bins
            .iter()
            .enumerate()
            .filter(|(_, bin)| bin.runs > 0)
            .map(|(at, bin)| Bar {
                at,
                from: 0.0,
                to: (f64::from(bin.runs) / f64::from(highest.max(1))) as f32,
                token: Token::Series(0),
            })
            .collect(),
    }
}

fn drawn(span: (i64, i64), plots: [Plot<'_>; 4], hovered: Hovered) -> [Graph; 4] {
    let mut places = 0_usize..;

    plots.map(|plot| {
        let picked = picked(&plot, places.next(), hovered);

        graph(span, &plot, picked)
    })
}

/// The split's groups, reading the hovered bucket of a stacked graph.
pub(crate) fn legend(found: &Trends, by: SplitBy, hovered: Hovered) -> Vec<LegendEntry> {
    let read = plots(found, by)
        .into_iter()
        .enumerate()
        .find_map(|(at, plot)| {
            let sample = picked(&plot, Some(at), hovered)?;

            (!plot.parts.is_empty()).then_some((plot, sample))
        });

    by.of(found)
        .iter()
        .enumerate()
        .map(|(at, group)| LegendEntry {
            label: plain(&group.label),
            token: colour(at),
            value: read.as_ref().and_then(|(plot, sample)| {
                plot.series.get(*sample).copied().flatten()?;
                let part = plot.parts.get(at)?.get(*sample)?;

                Some((plot.show)(part.get()))
            }),
        })
        .collect()
}

/// The parts of each bucket that has a total, stacked from the bottom.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a screen position needs no more than f32"
)]
fn stacked(plot: &Plot<'_>, top: f64) -> Vec<Bar> {
    let height = |value: f64| (value / top).clamp(0.0, 1.0) as f32;

    plot.series
        .iter()
        .enumerate()
        .filter(|(_, total)| total.is_some())
        .flat_map(|(at, _)| {
            plot.parts
                .iter()
                .enumerate()
                .scan(0.0, move |below, (group, part)| {
                    let value = part.get(at).map_or(0.0, |value| value.get());
                    let from = *below;
                    *below += value;

                    Some((value > 0.0).then(|| Bar {
                        at,
                        from: height(from),
                        to: height(*below),
                        token: colour(group),
                    }))
                })
                .flatten()
        })
        .collect()
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a screen position needs no more than f32, and epoch milliseconds keep their whole part"
)]
fn graph((from, to): (i64, i64), plot: &Plot<'_>, picked: Option<usize>) -> Graph {
    let Plot {
        name,
        resource,
        series,
        show,
        ..
    } = *plot;
    let split = !plot.parts.is_empty();
    let values = || series.iter().flatten().map(|value| value.get());
    let highest = values().fold(0.0, f64::max);
    let top = if highest > 0.0 { highest } else { 1.0 };
    let samples = series.len();
    let count = values().count() as f64;
    let shown = picked.map_or_else(
        || series.iter().rev().flatten().next().copied(),
        |at| series.get(at).copied().flatten(),
    );
    let summary = if count > 0.0 {
        let average = values().sum::<f64>() / count;

        format!("avg {}  max {}", show(average), show(highest))
    } else {
        "No data".to_owned()
    };

    Graph {
        name: name.into(),
        resource,
        latest: shown.map_or_else(|| "-".to_owned(), |value| show(value.get())),
        ago: picked.map(|at| {
            let share = (at as f64 + 0.5) / samples as f64;
            let middle = to.saturating_sub(from) as f64 * share;

            format!("{} ago", age(to, from.saturating_add(middle as i64)))
        }),
        cursor: picked.map(|at| {
            if split {
                (at as f32 + 0.5) / samples as f32
            } else {
                at as f32 / samples.saturating_sub(1).max(1) as f32
            }
        }),
        samples,
        summary,
        top: show(top),
        levels: Vec::new(),
        runs: if split { Vec::new() } else { runs(series, top) },
        median: Vec::new(),
        split,
        bars: stacked(plot, top),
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
            waiting: series([None, None]),
            run_ms: series([Some(95_000.0), Some(5_000.0)]),
            by_kind: Vec::new(),
            by_workspace: Vec::new(),
        }
    }

    #[test]
    fn only_the_cpu_and_memory_trends_are_tagged_with_a_resource() {
        let tags = graphs(&trends(), SplitBy::Kind, None).map(|graph| graph.resource);

        assert_eq!(
            tags,
            [Some(Resource::Cpu), Some(Resource::Memory), None, None]
        );
    }

    #[test]
    fn each_graph_says_its_last_value_and_its_window_figures() {
        let shown =
            graphs(&trends(), SplitBy::Kind, None).map(|graph| (graph.latest, graph.summary));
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
            waiting: [0.0, 0.0].map(Figure::from).to_vec(),
        }
    }

    #[test]
    fn a_split_graph_stacks_its_groups_and_the_legend_reads_the_hovered_bucket() {
        let found = Trends {
            by_workspace: vec![split("ws-a", [0.75, 2.0]), split("ws-b", [0.25, 1.0])],
            ..trends()
        };

        let [cpu, memory, ..] = graphs(&found, SplitBy::Workspace, Some((0, 0)));
        let bars: Vec<(usize, f32, f32, Token)> = cpu
            .bars
            .iter()
            .map(|bar| (bar.at, bar.from, bar.to, bar.token))
            .collect();
        let read: Vec<(String, Option<String>)> = legend(&found, SplitBy::Workspace, Some((0, 0)))
            .into_iter()
            .map(|entry| (entry.label, entry.value))
            .collect();

        assert_eq!(
            bars,
            [
                (0, 0.0, 0.25, Token::Series(0)),
                (0, 0.25, 1.0 / 3.0, Token::Series(1)),
                (1, 0.0, 2.0 / 3.0, Token::Series(0)),
                (1, 2.0 / 3.0, 1.0, Token::Series(1)),
            ]
        );
        assert_eq!((cpu.runs.len(), memory.bars.len()), (0, 0));
        assert_eq!(
            read,
            [
                ("ws-a".to_owned(), Some("0.8 cores".to_owned())),
                ("ws-b".to_owned(), Some("0.2 cores".to_owned())),
            ]
        );
    }

    #[test]
    fn an_unmeasured_bucket_reads_no_value_and_an_idle_graph_stays_split() {
        let found = Trends {
            cpu: vec![None, None],
            waiting: vec![Some(Figure::from(0.0)); 2],
            by_workspace: vec![split("ws-a", [0.0, 0.0])],
            ..trends()
        };

        let [_, _, queue, _] = graphs(&found, SplitBy::Workspace, None);
        let read = legend(&found, SplitBy::Workspace, Some((0, 0)));

        assert_eq!((queue.split, queue.bars.len()), (true, 0));
        assert_eq!(
            read.into_iter()
                .map(|entry| entry.value)
                .collect::<Vec<_>>(),
            [None]
        );
    }

    #[test]
    fn a_hovered_sample_replaces_the_last_value() {
        let [cpu, ..] = graphs(&trends(), SplitBy::Kind, Some((0, 0)));

        assert_eq!(
            (cpu.latest, cpu.ago),
            ("1.0 cores".to_owned(), Some("3m ago".to_owned()))
        );
    }
}
