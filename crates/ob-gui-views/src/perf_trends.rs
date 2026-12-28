//! The Trends view: what ended workspaces took, bucket by bucket.

use std::collections::BTreeMap;

use ob_gui_api::Token;
use ob_proto::gui::Figure;
use ob_proto::gui::perf::{Perf, PerfLoopPer, PerfLoopTrend, PerfTrend, PerfTrendMetric};

use crate::checks_trends::LegendEntry;
use crate::perf_fmt::duration;
use crate::perf_machine::{Bar, Graph, Hovered, runs};

/// One repo's graphs, or every repo's together.
#[derive(Debug, Clone, PartialEq)]
pub struct TrendRow {
    pub repo: Option<String>,
    /// A hovered graph is named by its place across every row.
    pub graphs: Vec<Graph>,
    /// The fix stages the row's loop graphs stack; empty without one.
    pub legend: Vec<LegendEntry>,
}

/// The fix stages, in the order a bucket's `by_kind` holds them.
const KINDS: [&str; 5] = ["Check fix", "Review fix", "CI fix", "AI fix", "Human fix"];

#[derive(Clone, Copy)]
enum Plot<'a> {
    Time(&'a PerfTrend),
    Loops(&'a PerfLoopTrend),
}

impl Plot<'_> {
    fn repo(self) -> Option<String> {
        match self {
            Self::Time(series) => series.repo.clone(),
            Self::Loops(series) => series.repo.clone(),
        }
    }

    const fn samples(self) -> usize {
        match self {
            Self::Time(series) => series.buckets.len(),
            Self::Loops(series) => series.buckets.len(),
        }
    }
}

fn legend(plots: &[(Plot<'_>, Option<usize>)]) -> Vec<LegendEntry> {
    let stacked = plots.iter().any(|(plot, _)| matches!(plot, Plot::Loops(_)));
    let hovered = plots.iter().find_map(|(plot, picked)| match plot {
        Plot::Loops(series) => series.buckets.get((*picked)?),
        Plot::Time(_) => None,
    });

    KINDS
        .iter()
        .zip(0_u8..)
        .filter(|_| stacked)
        .map(|(label, at)| LegendEntry {
            label: (*label).to_owned(),
            token: Token::Series(at),
            value: hovered
                .filter(|bucket| bucket.mean.is_some())
                .and_then(|bucket| bucket.by_kind.get(usize::from(at)))
                .map(|value| loops(value.get())),
        })
        .collect()
}

pub(crate) fn panel(perf: &Perf, by_repo: bool, hovered: Hovered) -> Option<Vec<TrendRow>> {
    let found = perf.trends.as_ref()?;
    let plots = found
        .series
        .iter()
        .map(Plot::Time)
        .chain(found.loops.iter().map(Plot::Loops));
    let by_row = plots
        .map(|plot| (plot.repo(), plot))
        .filter(|(repo, _)| repo.is_some() == by_repo)
        .fold(
            BTreeMap::<Option<String>, Vec<Plot<'_>>>::new(),
            |mut rows, (repo, plot)| {
                rows.entry(repo).or_default().push(plot);
                rows
            },
        );
    let rows: Vec<TrendRow> = by_row
        .into_iter()
        .scan(0_usize, |next, (repo, plots)| {
            let start = *next;
            *next = next.saturating_add(plots.len());
            let picked: Vec<(Plot<'_>, Option<usize>)> = plots
                .into_iter()
                .zip(start..)
                .map(|(plot, at)| {
                    let sample = hovered
                        .filter(|(graph, sample)| *graph == at && *sample < plot.samples())
                        .map(|(_, sample)| sample);
                    (plot, sample)
                })
                .collect();

            Some(TrendRow {
                repo,
                graphs: picked
                    .iter()
                    .map(|(plot, sample)| match plot {
                        Plot::Time(series) => graph(series, &found.bucket, *sample),
                        Plot::Loops(series) => loop_graph(series, &found.bucket, *sample),
                    })
                    .collect(),
                legend: legend(&picked),
            })
        })
        .collect();

    (!rows.is_empty()).then_some(rows)
}

fn loops(value: f64) -> String {
    format!("{value:.1}")
}

fn merged_prs(count: i64) -> String {
    let plural = if count == 1 { "" } else { "s" };

    format!("{count} merged PR{plural}")
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a screen position needs no more than f32"
)]
fn loop_graph(series: &PerfLoopTrend, bucket: &str, picked: Option<usize>) -> Graph {
    let (name, count): (_, fn(i64) -> String) = match series.per {
        PerfLoopPer::Workspace => ("Loops per finished workspace", workspaces),
        PerfLoopPer::Pr | PerfLoopPer::Unknown => ("Loops per merged PR", merged_prs),
    };
    let top = series
        .buckets
        .iter()
        .filter_map(|one| one.mean)
        .fold(0.0_f64, |top, value| top.max(value.get()));
    let top = if top > 0.0 { top } else { 1.0 };
    let height = |value: f64| (value / top).clamp(0.0, 1.0) as f32;
    let hovered = picked.and_then(|sample| series.buckets.get(sample));
    let bars = series
        .buckets
        .iter()
        .enumerate()
        .flat_map(|(at, one)| {
            one.by_kind
                .iter()
                .zip(0_u8..)
                .scan(0.0, move |below, (value, kind)| {
                    let from = *below;
                    *below += value.get();

                    Some((value.get() > 0.0).then(|| Bar {
                        at,
                        from: height(from),
                        to: height(*below),
                        token: Token::Series(kind),
                    }))
                })
                .flatten()
        })
        .collect();
    let value =
        |value: Option<Figure>| value.map_or_else(|| "-".to_owned(), |mean| loops(mean.get()));

    Graph {
        name,
        resource: None,
        latest: value(hovered.map_or(Some(series.mean), |one| one.mean)),
        ago: hovered.map(|one| format!("{}  \u{b7}  {}", one.label, count(one.count))),
        cursor: picked.map(|sample| (sample as f32 + 0.5) / series.buckets.len() as f32),
        samples: series.buckets.len(),
        summary: format!(
            "mean {}  {}  per {bucket}",
            loops(series.mean.get()),
            count(series.count)
        ),
        top: loops(top),
        levels: Vec::new(),
        runs: Vec::new(),
        split: true,
        bars,
    }
}

fn workspaces(count: i64) -> String {
    let plural = if count == 1 { "" } else { "s" };

    format!("{count} workspace{plural}")
}

fn time(value: Option<Figure>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| duration(value.get()))
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a screen position needs no more than f32"
)]
fn graph(series: &PerfTrend, bucket: &str, picked: Option<usize>) -> Graph {
    let means: Vec<Option<Figure>> = series.buckets.iter().map(|one| one.mean_ms).collect();
    let top = means
        .iter()
        .flatten()
        .fold(1.0_f64, |top, value| top.max(value.get()));
    let hovered = picked.and_then(|sample| series.buckets.get(sample));
    let last = series.buckets.len().saturating_sub(1).max(1) as f32;

    Graph {
        name: match series.metric {
            PerfTrendMetric::Queue => "Queue wait per workspace",
            PerfTrendMetric::Run | PerfTrendMetric::Unknown => "Check runtime per workspace",
        },
        resource: None,
        latest: time(hovered.map_or(series.mean_ms, |one| one.mean_ms)),
        ago: hovered.map(|one| {
            format!(
                "{}  \u{b7}  median {}  \u{b7}  {}",
                one.label,
                time(one.median_ms),
                workspaces(one.count)
            )
        }),
        cursor: picked.map(|sample| sample as f32 / last),
        samples: series.buckets.len(),
        summary: format!(
            "mean {}  {}  per {bucket}",
            time(series.mean_ms),
            workspaces(series.count)
        ),
        top: duration(top),
        levels: Vec::new(),
        runs: runs(&means, top),
        split: false,
        bars: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn perf() -> Perf {
        serde_json::from_str(include_str!(
            "../../../proto/fixtures/gui/gui-perf.full.json"
        ))
        .unwrap()
    }

    #[rstest]
    #[case::together(false, &[None])]
    #[case::by_repo(true, &[Some("alpha"), Some("beta")])]
    fn draws_the_runtime_and_queue_graphs_of_each_row(
        #[case] by_repo: bool,
        #[case] repos: &[Option<&str>],
    ) {
        let rows = panel(&perf(), by_repo, None).unwrap();

        let shown: Vec<(Option<&str>, Vec<&str>)> = rows
            .iter()
            .map(|row| {
                (
                    row.repo.as_deref(),
                    row.graphs.iter().map(|graph| graph.name).collect(),
                )
            })
            .collect();
        let names = |repo: Option<&str>| {
            let mut names = vec![
                "Check runtime per workspace",
                "Queue wait per workspace",
                "Loops per merged PR",
            ];
            if repo.is_none() {
                names.push("Loops per finished workspace");
            }
            names
        };
        assert_eq!(
            shown,
            repos
                .iter()
                .map(|repo| (*repo, names(*repo)))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_hovered_bucket_reads_its_date_median_and_count() {
        let rows = panel(&perf(), false, Some((0, 6))).unwrap();
        let graphs = &rows[0].graphs;

        assert_eq!(
            (
                graphs[0].latest.as_str(),
                graphs[0].ago.as_deref(),
                graphs[0].cursor,
                graphs[1].cursor
            ),
            (
                "50m00s",
                Some("2026-12-26  \u{b7}  median 50m00s  \u{b7}  4 workspaces"),
                Some(1.0),
                None
            )
        );
    }

    #[test]
    fn a_hovered_loop_bucket_stacks_and_reads_its_kinds() {
        let rows = panel(&perf(), false, Some((2, 6))).unwrap();
        let graph = &rows[0].graphs[2];

        let edges: Vec<(usize, f32)> = graph
            .bars
            .iter()
            .filter(|bar| bar.at == 6)
            .map(|bar| (usize::from(bar.token == Token::Series(2)), bar.to))
            .collect();
        let values: Vec<Option<&str>> = rows[0]
            .legend
            .iter()
            .map(|entry| entry.value.as_deref())
            .collect();
        assert_eq!(
            (graph.latest.as_str(), graph.ago.as_deref(), edges, values),
            (
                "2.0",
                Some("2026-12-26  \u{b7}  4 merged PRs"),
                vec![(0, 0.5), (1, 0.75), (0, 1.0)],
                vec![
                    Some("1.0"),
                    Some("0.0"),
                    Some("0.5"),
                    Some("0.5"),
                    Some("0.0")
                ]
            )
        );
    }

    #[test]
    fn an_empty_bucket_breaks_the_line() {
        let rows = panel(&perf(), false, None).unwrap();

        let lengths: Vec<usize> = rows[0].graphs[0].runs.iter().map(Vec::len).collect();
        assert_eq!(lengths, [2, 4]);
    }
}
