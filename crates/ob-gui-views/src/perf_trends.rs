//! The Trends view: what ended workspaces and merged PRs took, bucket by bucket.

use std::borrow::Cow;
use std::collections::BTreeSet;

use ob_gui_api::Token;
use ob_proto::gui::Figure;
use ob_proto::gui::perf::{
    Perf, PerfLoopPer, PerfLoopTrend, PerfPrMetric, PerfPrTrend, PerfTrend, PerfTrendBucket,
    PerfTrendMetric, PerfTurnTrend, PerfTurnsPer,
};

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

/// Past the check graphs, so a hovered stage graph is never taken for one of them.
const REACH_AT: usize = 1000;

/// The time to reach each stage: every stage with a graph to show, and the graphs of those not hidden.
#[derive(Debug, Clone, PartialEq)]
pub struct ReachPanel {
    /// Each stage and whether it is shown.
    pub stages: Vec<(String, bool)>,
    /// The place of the first graph, for hovering.
    pub first: usize,
    pub graphs: Vec<Graph>,
}

pub(crate) fn reach(
    perf: &Perf,
    hidden: &BTreeSet<String>,
    hovered: Hovered,
) -> Option<ReachPanel> {
    let found = perf.trends.as_ref()?;
    let stages: Vec<(String, bool)> = found
        .reach
        .iter()
        .map(|series| (series.stage.clone(), !hidden.contains(&series.stage)))
        .collect();
    let graphs = found
        .reach
        .iter()
        .filter(|series| !hidden.contains(&series.stage))
        .enumerate()
        .map(|(at, series)| {
            let picked = picked(hovered, REACH_AT.saturating_add(at), series.buckets.len());

            Plot {
                name: series.stage.clone().into(),
                mean: series.mean_ms,
                count: series.count,
                buckets: &series.buckets,
            }
            .graph(&found.bucket, picked)
        })
        .collect();

    (!stages.is_empty()).then_some(ReachPanel {
        stages,
        first: REACH_AT,
        graphs,
    })
}

fn picked(hovered: Hovered, at: usize, samples: usize) -> Option<usize> {
    hovered
        .filter(|(graph, sample)| *graph == at && *sample < samples)
        .map(|(_, sample)| sample)
}

/// What the turns graph counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum TurnsPer {
    #[default]
    Pr,
    Workspace,
}

impl TurnsPer {
    const fn wire(self) -> PerfTurnsPer {
        match self {
            Self::Pr => PerfTurnsPer::Pr,
            Self::Workspace => PerfTurnsPer::Workspace,
        }
    }
}

/// One graph's series.
#[derive(Clone, Copy)]
enum Source<'a> {
    Check(&'a PerfTrend),
    Turns(&'a PerfTurnTrend),
    Loops(&'a PerfLoopTrend),
    Prs(&'a PerfPrTrend),
}

impl<'a> Source<'a> {
    fn repo(self) -> Option<&'a str> {
        match self {
            Self::Check(series) => series.repo.as_deref(),
            Self::Turns(series) => series.repo.as_deref(),
            Self::Loops(series) => series.repo.as_deref(),
            Self::Prs(series) => series.repo.as_deref(),
        }
    }

    const fn samples(self) -> usize {
        match self {
            Self::Check(series) => series.buckets.len(),
            Self::Turns(series) => series.buckets.len(),
            Self::Loops(series) => series.buckets.len(),
            Self::Prs(series) => series.buckets.len(),
        }
    }
}

fn legend(plots: &[(Source<'_>, Option<usize>)]) -> Vec<LegendEntry> {
    let stacked = plots
        .iter()
        .any(|(plot, _)| matches!(plot, Source::Loops(_)));
    let hovered = plots.iter().find_map(|(plot, picked)| match plot {
        Source::Loops(series) => series.buckets.get((*picked)?),
        Source::Check(_) | Source::Turns(_) | Source::Prs(_) => None,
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

pub(crate) fn panel(
    perf: &Perf,
    by_repo: bool,
    per: TurnsPer,
    hovered: Hovered,
) -> Option<Vec<TrendRow>> {
    let found = perf.trends.as_ref()?;
    // A workspace's turns have no repo, so split by repo they have no row.
    let turns = found
        .turns
        .iter()
        .filter(|series| series.per == per.wire())
        .map(Source::Turns);
    let mut shown: Vec<Source<'_>> = found
        .series
        .iter()
        .map(Source::Check)
        .chain(turns)
        .chain(found.loops.iter().map(Source::Loops))
        .chain(found.prs.iter().map(Source::Prs))
        .filter(|source| source.repo().is_some() == by_repo)
        .collect();
    shown.sort_by_key(|source| source.repo());
    let picked = shown.into_iter().enumerate().map(|(at, source)| {
        let sample = hovered
            .filter(|(graph, sample)| *graph == at && *sample < source.samples())
            .map(|(_, sample)| sample);

        (source, sample)
    });
    let rows: Vec<TrendRow> = picked
        .collect::<Vec<_>>()
        .chunk_by(|(one, _), (other, _)| one.repo() == other.repo())
        .map(|row| TrendRow {
            repo: row
                .first()
                .and_then(|(source, _)| source.repo())
                .map(str::to_owned),
            graphs: row
                .iter()
                .map(|(source, picked)| match source {
                    Source::Check(series) => check_graph(series, &found.bucket, *picked),
                    Source::Turns(series) => turns_graph(series, &found.bucket, *picked),
                    Source::Loops(series) => loop_graph(series, &found.bucket, *picked),
                    Source::Prs(series) => pr_graph(series, &found.bucket, *picked),
                })
                .collect(),
            legend: legend(row),
        })
        .collect();

    (!rows.is_empty()).then_some(rows)
}

fn counted(count: i64, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };

    format!("{count} {noun}{plural}")
}

fn loops(value: f64) -> String {
    format!("{value:.1}")
}

fn merged_prs(count: i64) -> String {
    counted(count, "merged PR")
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
        name: name.into(),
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
        median: Vec::new(),
        split: true,
        bars,
    }
}

fn workspaces(count: i64) -> String {
    counted(count, "workspace")
}

fn time(value: Option<Figure>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| duration(value.get()))
}

/// One series to graph.
struct Plot<'a> {
    name: Cow<'static, str>,
    mean: Option<Figure>,
    count: i64,
    buckets: &'a [PerfTrendBucket],
}

/// A turn count to one decimal.
fn tenths(value: f64) -> String {
    format!("{}", (value * 10.0).round() / 10.0)
}

fn amount(value: Option<Figure>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| tenths(value.get()))
}

/// The line of `means` under `top`, and where the hovered bucket sits on it.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a screen position needs no more than f32"
)]
fn plot(means: &[Option<Figure>], picked: Option<usize>) -> (f64, Option<f32>) {
    let top = means
        .iter()
        .flatten()
        .fold(1.0_f64, |top, value| top.max(value.get()));
    let last = means.len().saturating_sub(1).max(1) as f32;

    (top, picked.map(|sample| sample as f32 / last))
}

fn check_graph(series: &PerfTrend, bucket: &str, picked: Option<usize>) -> Graph {
    let name = match series.metric {
        PerfTrendMetric::Queue => "Queue wait per workspace",
        PerfTrendMetric::Run | PerfTrendMetric::Unknown => "Check runtime per workspace",
    };

    Plot {
        name: name.into(),
        mean: series.mean_ms,
        count: series.count,
        buckets: &series.buckets,
    }
    .graph(bucket, picked)
}

impl Plot<'_> {
    fn graph(self, bucket: &str, picked: Option<usize>) -> Graph {
        let means: Vec<Option<Figure>> = self.buckets.iter().map(|one| one.mean_ms).collect();
        let (top, cursor) = plot(&means, picked);
        let hovered = picked.and_then(|sample| self.buckets.get(sample));

        Graph {
            name: self.name,
            resource: None,
            latest: time(hovered.map_or(self.mean, |one| one.mean_ms)),
            ago: hovered.map(|one| {
                format!(
                    "{}  \u{b7}  median {}  \u{b7}  {}",
                    one.label,
                    time(one.median_ms),
                    workspaces(one.count)
                )
            }),
            cursor,
            samples: self.buckets.len(),
            summary: format!(
                "mean {}  {}  per {bucket}",
                time(self.mean),
                workspaces(self.count)
            ),
            top: duration(top),
            levels: Vec::new(),
            runs: runs(&means, top),
            median: Vec::new(),
            split: false,
            bars: Vec::new(),
        }
    }
}

fn turns_graph(series: &PerfTurnTrend, bucket: &str, picked: Option<usize>) -> Graph {
    let means: Vec<Option<Figure>> = series.buckets.iter().map(|one| one.mean).collect();
    let (top, cursor) = plot(&means, picked);
    let hovered = picked.and_then(|sample| series.buckets.get(sample));
    let (name, noun) = match series.per {
        PerfTurnsPer::Workspace => ("Turns per finished workspace", "workspace"),
        PerfTurnsPer::Pr | PerfTurnsPer::Unknown => ("Turns per merged PR", "PR"),
    };

    Graph {
        name: name.into(),
        resource: None,
        latest: amount(hovered.map_or(series.mean, |one| one.mean)),
        ago: hovered.map(|one| {
            format!(
                "{}  \u{b7}  median {}  \u{b7}  {}",
                one.label,
                amount(one.median),
                counted(one.count, noun)
            )
        }),
        cursor,
        samples: series.buckets.len(),
        summary: format!(
            "mean {}  {}  per {bucket}",
            amount(series.mean),
            counted(series.count, noun)
        ),
        top: tenths(top),
        levels: Vec::new(),
        runs: runs(&means, top),
        median: Vec::new(),
        split: false,
        bars: Vec::new(),
    }
}

fn pr_graph(series: &PerfPrTrend, bucket: &str, picked: Option<usize>) -> Graph {
    let means: Vec<Option<Figure>> = series.buckets.iter().map(|one| one.mean).collect();
    let medians: Vec<Option<Figure>> = series.buckets.iter().map(|one| one.median).collect();
    let highest: Vec<Option<Figure>> = means.iter().chain(&medians).copied().collect();
    let (top, _) = plot(&highest, None);
    let (_, cursor) = plot(&means, picked);
    let hovered = picked.and_then(|sample| series.buckets.get(sample));
    let name = match series.metric {
        PerfPrMetric::Failed => "Failed runs per PR",
        PerfPrMetric::Reruns => "Reruns per PR",
        PerfPrMetric::Runs | PerfPrMetric::Unknown => "Check runs per PR",
    };

    Graph {
        name: name.into(),
        resource: None,
        latest: amount(hovered.map_or(series.mean, |one| one.mean)),
        ago: hovered.map(|one| {
            format!(
                "{}  \u{b7}  median {}  \u{b7}  {}",
                one.label,
                amount(one.median),
                merged_prs(one.count)
            )
        }),
        cursor,
        samples: series.buckets.len(),
        summary: format!(
            "mean {}  {}  per {bucket}",
            amount(series.mean),
            merged_prs(series.count)
        ),
        top: tenths(top),
        levels: Vec::new(),
        runs: runs(&means, top),
        median: runs(&medians, top),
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
        let rows = panel(&perf(), by_repo, TurnsPer::Pr, None).unwrap();

        let shown: Vec<(Option<&str>, Vec<&str>)> = rows
            .iter()
            .map(|row| {
                (
                    row.repo.as_deref(),
                    row.graphs.iter().map(|graph| graph.name.as_ref()).collect(),
                )
            })
            .collect();
        let names = |repo: Option<&str>| {
            let mut names = vec![
                "Check runtime per workspace",
                "Queue wait per workspace",
                "Turns per merged PR",
                "Loops per merged PR",
            ];
            if repo.is_none() {
                names.push("Loops per finished workspace");
            }
            if repo != Some("beta") {
                names.extend(["Check runs per PR", "Failed runs per PR", "Reruns per PR"]);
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
    fn a_hovered_pr_bucket_reads_its_median_and_merged_prs() {
        let rows = panel(&perf(), false, TurnsPer::Pr, Some((5, 6))).unwrap();
        let graph = &rows[0].graphs[5];

        assert_eq!(
            (
                graph.latest.as_str(),
                graph.ago.as_deref(),
                graph.median.len()
            ),
            (
                "6",
                Some("2026-12-26  \u{b7}  median 5  \u{b7}  2 merged PRs"),
                1
            )
        );
    }

    #[test]
    fn a_hovered_bucket_reads_its_date_median_and_count() {
        let rows = panel(&perf(), false, TurnsPer::Pr, Some((0, 6))).unwrap();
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

    #[rstest]
    #[case::all(&[], &["plan", "merged"])]
    #[case::one_hidden(&["plan"], &["merged"])]
    fn graphs_each_stage_not_hidden(#[case] hidden: &[&str], #[case] shown: &[&str]) {
        let hidden = hidden.iter().map(|stage| (*stage).to_owned()).collect();

        let panel = reach(&perf(), &hidden, None).unwrap();

        let graphs: Vec<&str> = panel
            .graphs
            .iter()
            .map(|graph| graph.name.as_ref())
            .collect();
        assert_eq!((panel.stages.len(), graphs.as_slice()), (2, shown));
    }

    #[test]
    fn an_empty_bucket_breaks_the_line() {
        let rows = panel(&perf(), false, TurnsPer::Pr, None).unwrap();

        let lengths: Vec<usize> = rows[0].graphs[0].runs.iter().map(Vec::len).collect();
        assert_eq!(lengths, [2, 4]);
    }

    #[rstest]
    #[case::per_pr(
        TurnsPer::Pr,
        "Turns per merged PR",
        "12.4",
        "mean 12.4  9 PRs  per 1d"
    )]
    #[case::per_workspace(
        TurnsPer::Workspace,
        "Turns per finished workspace",
        "21.5",
        "mean 21.5  8 workspaces  per 1d"
    )]
    fn the_turns_graph_follows_the_pick(
        #[case] per: TurnsPer,
        #[case] name: &str,
        #[case] latest: &str,
        #[case] summary: &str,
    ) {
        let rows = panel(&perf(), false, per, None).unwrap();
        let turns = &rows[0].graphs[2];

        assert_eq!(
            (
                turns.name.as_ref(),
                turns.latest.as_str(),
                turns.summary.as_str()
            ),
            (name, latest, summary)
        );
    }

    #[test]
    fn a_hovered_loop_bucket_stacks_and_reads_its_kinds() {
        let rows = panel(&perf(), false, TurnsPer::Pr, Some((3, 6))).unwrap();
        let graph = &rows[0].graphs[3];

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
}
