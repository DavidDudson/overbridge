//! The Trends view: what ended workspaces and merged PRs took, bucket by bucket.

use std::borrow::Cow;
use std::collections::BTreeSet;

use ob_gui_api::Token;
use ob_proto::gui::Figure;
use ob_proto::gui::perf::{
    Perf, PerfLoopPer, PerfLoopTrend, PerfPrMetric, PerfPrTrend, PerfTrend, PerfTrendBucket,
    PerfTrendMetric, PerfTurnTrend, PerfTurnsPer,
};

use crate::chart::{Bucket, Graph, Marks, Series, line, stacked, ticks};
use crate::checks_trends::LegendEntry;
use crate::perf_fmt::duration;

/// One repo's graphs, or every repo's together.
#[derive(Debug, Clone, PartialEq)]
pub struct TrendRow {
    pub repo: Option<String>,
    pub graphs: Vec<Graph>,
    /// The fix stages the row's loop graphs stack; empty without one.
    pub legend: Vec<LegendEntry>,
}

/// The fix stages, in the order a bucket's `by_kind` holds them.
const KINDS: [&str; 5] = ["Check fix", "Review fix", "CI fix", "AI fix", "Human fix"];

/// Past the check graphs, so a stage graph never shares one of their element ids.
const REACH_AT: usize = 1000;

/// The time to reach each stage: every stage with a graph to show, and the graphs of those not hidden.
#[derive(Debug, Clone, PartialEq)]
pub struct ReachPanel {
    /// Each stage and whether it is shown.
    pub stages: Vec<(String, bool)>,
    /// The place of the first graph among all of the view's.
    pub first: usize,
    pub graphs: Vec<Graph>,
}

pub(crate) fn reach(perf: &Perf, hidden: &BTreeSet<String>) -> Option<ReachPanel> {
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
        .map(|series| {
            Plot {
                name: series.stage.clone().into(),
                mean: series.mean_ms,
                count: series.count,
                buckets: &series.buckets,
            }
            .graph(&found.bucket)
        })
        .collect();

    (!stages.is_empty()).then_some(ReachPanel {
        stages,
        first: REACH_AT,
        graphs,
    })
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
}

fn legend(plots: &[Source<'_>]) -> Vec<LegendEntry> {
    let stacked = plots.iter().any(|plot| matches!(plot, Source::Loops(_)));

    KINDS
        .iter()
        .zip(0_u8..)
        .filter(|_| stacked)
        .map(|(label, at)| LegendEntry {
            label: (*label).to_owned(),
            token: Token::Series(at),
        })
        .collect()
}

pub(crate) fn panel(perf: &Perf, by_repo: bool, per: TurnsPer) -> Option<Vec<TrendRow>> {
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
    let rows: Vec<TrendRow> = shown
        .chunk_by(|one, other| one.repo() == other.repo())
        .map(|row| TrendRow {
            repo: row
                .first()
                .and_then(|source| source.repo())
                .map(str::to_owned),
            graphs: row
                .iter()
                .map(|source| match source {
                    Source::Check(series) => check_graph(series, &found.bucket),
                    Source::Turns(series) => turns_graph(series, &found.bucket),
                    Source::Loops(series) => loop_graph(series, &found.bucket),
                    Source::Prs(series) => pr_graph(series, &found.bucket),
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

fn loop_graph(series: &PerfLoopTrend, bucket: &str) -> Graph {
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
    let groups = KINDS
        .iter()
        .enumerate()
        .zip(0_u8..)
        .map(|((kind, label), token)| {
            let values = series
                .buckets
                .iter()
                .map(|one| {
                    one.by_kind
                        .get(kind)
                        .map(|value| value.get())
                        .filter(|value| *value > 0.0)
                })
                .collect();

            ((*label).to_owned(), Token::Series(token), values)
        })
        .collect();

    Graph {
        name: name.into(),
        resource: None,
        latest: loops(series.mean.get()),
        summary: format!(
            "mean {}  {}  per {bucket}",
            loops(series.mean.get()),
            count(series.count)
        ),
        levels: Vec::new(),
        ticks: ticks(top, loops),
        buckets: series
            .buckets
            .iter()
            .map(|one| Bucket {
                tick: one.label.clone(),
                title: format!(
                    "{}  \u{b7}  mean {}  \u{b7}  {}",
                    one.label,
                    one.mean
                        .map_or_else(|| "-".to_owned(), |mean| loops(mean.get())),
                    count(one.count)
                ),
            })
            .collect(),
        marks: Marks::Bars,
        series: stacked(groups, series.buckets.len(), top, loops),
    }
}

fn workspaces(count: i64) -> String {
    counted(count, "workspace")
}

fn time(value: Option<Figure>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| duration(value.get()))
}

/// One series to graph.
pub(crate) struct Plot<'a> {
    pub(crate) name: Cow<'static, str>,
    pub(crate) mean: Option<Figure>,
    pub(crate) count: i64,
    pub(crate) buckets: &'a [PerfTrendBucket],
}

/// A turn count to one decimal.
fn tenths(value: f64) -> String {
    format!("{}", (value * 10.0).round() / 10.0)
}

fn amount(value: Option<Figure>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| tenths(value.get()))
}

/// The top of a plot of `values`, never under one.
fn highest(values: &[Option<Figure>]) -> f64 {
    values
        .iter()
        .flatten()
        .fold(1.0_f64, |top, value| top.max(value.get()))
}

fn values(series: &[Option<Figure>]) -> impl Iterator<Item = Option<f64>> {
    series.iter().map(|value| value.map(Figure::get))
}

fn mean_line(
    means: &[Option<Figure>],
    token: Token,
    name: &str,
    top: f64,
    show: fn(f64) -> String,
) -> Series {
    line(name, token, values(means), top, show)
}

fn check_graph(series: &PerfTrend, bucket: &str) -> Graph {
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
    .graph(bucket)
}

impl Plot<'_> {
    pub(crate) fn graph(self, bucket: &str) -> Graph {
        let means: Vec<Option<Figure>> = self.buckets.iter().map(|one| one.mean_ms).collect();
        let top = highest(&means);

        Graph {
            name: self.name,
            resource: None,
            latest: time(self.mean),
            summary: format!(
                "mean {}  {}  per {bucket}",
                time(self.mean),
                workspaces(self.count)
            ),
            levels: Vec::new(),
            ticks: ticks(top, duration),
            buckets: self
                .buckets
                .iter()
                .map(|one| Bucket {
                    tick: one.label.clone(),
                    title: format!(
                        "{}  \u{b7}  median {}  \u{b7}  {}",
                        one.label,
                        time(one.median_ms),
                        workspaces(one.count)
                    ),
                })
                .collect(),
            marks: Marks::Lines,
            series: vec![mean_line(&means, Token::Series(0), "mean", top, duration)],
        }
    }
}

fn turns_graph(series: &PerfTurnTrend, bucket: &str) -> Graph {
    let means: Vec<Option<Figure>> = series.buckets.iter().map(|one| one.mean).collect();
    let top = highest(&means);
    let (name, noun) = match series.per {
        PerfTurnsPer::Workspace => ("Turns per finished workspace", "workspace"),
        PerfTurnsPer::Pr | PerfTurnsPer::Unknown => ("Turns per merged PR", "PR"),
    };

    Graph {
        name: name.into(),
        resource: None,
        latest: amount(series.mean),
        summary: format!(
            "mean {}  {}  per {bucket}",
            amount(series.mean),
            counted(series.count, noun)
        ),
        levels: Vec::new(),
        ticks: ticks(top, tenths),
        buckets: series
            .buckets
            .iter()
            .map(|one| Bucket {
                tick: one.label.clone(),
                title: format!(
                    "{}  \u{b7}  median {}  \u{b7}  {}",
                    one.label,
                    amount(one.median),
                    counted(one.count, noun)
                ),
            })
            .collect(),
        marks: Marks::Lines,
        series: vec![mean_line(&means, Token::Series(0), "mean", top, tenths)],
    }
}

fn pr_graph(series: &PerfPrTrend, bucket: &str) -> Graph {
    let means: Vec<Option<Figure>> = series.buckets.iter().map(|one| one.mean).collect();
    let medians: Vec<Option<Figure>> = series.buckets.iter().map(|one| one.median).collect();
    let top = highest(&means).max(highest(&medians));
    let name = match series.metric {
        PerfPrMetric::Failed => "Failed runs per PR",
        PerfPrMetric::Reruns => "Reruns per PR",
        PerfPrMetric::Runs | PerfPrMetric::Unknown => "Check runs per PR",
    };

    Graph {
        name: name.into(),
        resource: None,
        latest: amount(series.mean),
        summary: format!(
            "mean {}  {}  per {bucket}",
            amount(series.mean),
            merged_prs(series.count)
        ),
        levels: Vec::new(),
        ticks: ticks(top, tenths),
        buckets: series
            .buckets
            .iter()
            .map(|one| Bucket {
                tick: one.label.clone(),
                title: format!("{}  \u{b7}  {}", one.label, merged_prs(one.count)),
            })
            .collect(),
        marks: Marks::Lines,
        // the median first, so the mean is drawn over it
        series: vec![
            mean_line(&medians, Token::InkMuted, "median", top, tenths),
            mean_line(&means, Token::Series(0), "mean", top, tenths),
        ],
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
        let rows = panel(&perf(), by_repo, TurnsPer::Pr).unwrap();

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

    #[rstest]
    #[case::check(
        0,
        "2026-12-26  \u{b7}  median 50m00s  \u{b7}  4 workspaces",
        &[("mean", "50m00s")]
    )]
    #[case::pr(
        5,
        "2026-12-26  \u{b7}  2 merged PRs",
        &[("median", "5"), ("mean", "6")]
    )]
    #[case::loops(
        3,
        "2026-12-26  \u{b7}  mean 2.0  \u{b7}  4 merged PRs",
        &[("Check fix", "1.0"), ("CI fix", "0.5"), ("AI fix", "0.5")]
    )]
    fn a_bucket_reads_its_date_and_values(
        #[case] graph: usize,
        #[case] title: &str,
        #[case] values: &[(&str, &str)],
    ) {
        let rows = panel(&perf(), false, TurnsPer::Pr).unwrap();

        let read = rows[0].graphs[graph].reading(6).unwrap();

        let shown: Vec<(&str, &str)> = read
            .rows
            .iter()
            .map(|(_, name, value)| (*name, *value))
            .collect();
        assert_eq!((read.title, shown.as_slice()), (title, values));
    }

    #[rstest]
    #[case::all(&[], &["plan", "merged"])]
    #[case::one_hidden(&["plan"], &["merged"])]
    fn graphs_each_stage_not_hidden(#[case] hidden: &[&str], #[case] shown: &[&str]) {
        let hidden = hidden.iter().map(|stage| (*stage).to_owned()).collect();

        let panel = reach(&perf(), &hidden).unwrap();

        let graphs: Vec<&str> = panel
            .graphs
            .iter()
            .map(|graph| graph.name.as_ref())
            .collect();
        assert_eq!((panel.stages.len(), graphs.as_slice()), (2, shown));
    }

    #[test]
    fn an_empty_bucket_breaks_the_line() {
        let rows = panel(&perf(), false, TurnsPer::Pr).unwrap();
        let graph = &rows[0].graphs[0];

        let lengths: Vec<usize> = graph.runs(&graph.series[0]).iter().map(Vec::len).collect();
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
        let rows = panel(&perf(), false, per).unwrap();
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
    fn a_loop_bucket_stacks_its_fix_stages() {
        let rows = panel(&perf(), false, TurnsPer::Pr).unwrap();

        let tops: Vec<f32> = rows[0].graphs[3]
            .series
            .iter()
            .filter_map(|series| series.points[6].as_ref())
            .map(|point| point.up)
            .collect();

        assert_eq!(tops, [0.5, 0.75, 1.0]);
    }
}
