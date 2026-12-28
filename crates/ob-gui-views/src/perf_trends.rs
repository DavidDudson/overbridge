//! The Trends view: what ended workspaces and merged PRs took, bucket by bucket.

use ob_proto::gui::Figure;
use ob_proto::gui::perf::{Perf, PerfPrMetric, PerfPrTrend, PerfTrend, PerfTrendMetric};

use crate::perf_fmt::duration;
use crate::perf_machine::{Graph, Hovered, runs};

/// One row of graphs: a repo's, or every repo's together.
#[derive(Debug, Clone, PartialEq)]
pub struct TrendRow {
    /// Set on the first row of each repo.
    pub repo: Option<String>,
    /// A hovered graph is named by its place across every row.
    pub graphs: Vec<Graph>,
}

/// What the figures of a series are of.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Per {
    Workspace,
    Pr,
}

/// A wire series of either kind.
struct Series<'a> {
    repo: Option<&'a str>,
    per: Per,
    name: &'static str,
    mean: Option<Figure>,
    count: i64,
    points: Vec<Point<'a>>,
}

struct Point<'a> {
    label: &'a str,
    mean: Option<Figure>,
    median: Option<Figure>,
    count: i64,
}

impl<'a> From<&'a PerfTrend> for Series<'a> {
    fn from(series: &'a PerfTrend) -> Self {
        Self {
            repo: series.repo.as_deref(),
            per: Per::Workspace,
            name: match series.metric {
                PerfTrendMetric::Queue => "Queue wait per workspace",
                PerfTrendMetric::Run | PerfTrendMetric::Unknown => "Check runtime per workspace",
            },
            mean: series.mean_ms,
            count: series.count,
            points: series
                .buckets
                .iter()
                .map(|one| Point {
                    label: &one.label,
                    mean: one.mean_ms,
                    median: one.median_ms,
                    count: one.count,
                })
                .collect(),
        }
    }
}

impl<'a> From<&'a PerfPrTrend> for Series<'a> {
    fn from(series: &'a PerfPrTrend) -> Self {
        Self {
            repo: series.repo.as_deref(),
            per: Per::Pr,
            name: match series.metric {
                PerfPrMetric::Failed => "Failed runs per PR",
                PerfPrMetric::Reruns => "Reruns per PR",
                PerfPrMetric::Runs | PerfPrMetric::Unknown => "Check runs per PR",
            },
            mean: series.mean,
            count: series.count,
            points: series
                .buckets
                .iter()
                .map(|one| Point {
                    label: &one.label,
                    mean: one.mean,
                    median: one.median,
                    count: one.count,
                })
                .collect(),
        }
    }
}

pub(crate) fn panel(perf: &Perf, by_repo: bool, hovered: Hovered) -> Option<Vec<TrendRow>> {
    let found = perf.trends.as_ref()?;
    let mut shown: Vec<Series<'_>> = found
        .series
        .iter()
        .map(Series::from)
        .chain(found.prs.iter().map(Series::from))
        .filter(|series| series.repo.is_some() == by_repo)
        .collect();
    // Stable, so each row keeps the order its metrics came in.
    shown.sort_by_key(|series| (series.repo, series.per));
    let graphs = shown.iter().enumerate().map(|(at, series)| {
        let picked = hovered
            .filter(|(graph, sample)| *graph == at && *sample < series.points.len())
            .map(|(_, sample)| sample);

        (
            (series.repo, series.per),
            graph(series, &found.bucket, picked),
        )
    });
    let rows = graphs.fold(
        Vec::<((Option<&str>, Per), Vec<Graph>)>::new(),
        |mut rows, (key, graph)| {
            match rows.last_mut() {
                Some((last, graphs)) if *last == key => graphs.push(graph),
                _ => rows.push((key, vec![graph])),
            }
            rows
        },
    );
    let repeats = std::iter::once(false).chain(
        rows.windows(2)
            .map(|pair| matches!(pair, [(before, _), (after, _)] if before.0 == after.0)),
    );
    let rows: Vec<TrendRow> = repeats
        .zip(&rows)
        .map(|(repeat, ((repo, _), graphs))| TrendRow {
            repo: repo.filter(|_| !repeat).map(str::to_owned),
            graphs: graphs.clone(),
        })
        .collect();

    (!rows.is_empty()).then_some(rows)
}

fn counted(count: i64, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };

    format!("{count} {noun}{plural}")
}

fn figure(per: Per, value: Option<Figure>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| amount(per, value.get()))
}

fn amount(per: Per, value: f64) -> String {
    match per {
        Per::Workspace => duration(value),
        Per::Pr => format!("{value}"),
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a screen position needs no more than f32"
)]
fn graph(series: &Series<'_>, bucket: &str, picked: Option<usize>) -> Graph {
    let per = series.per;
    let noun = match per {
        Per::Workspace => "workspace",
        Per::Pr => "merged PR",
    };
    let means: Vec<Option<Figure>> = series.points.iter().map(|one| one.mean).collect();
    let medians: Vec<Option<Figure>> = match per {
        Per::Workspace => Vec::new(),
        Per::Pr => series.points.iter().map(|one| one.median).collect(),
    };
    let top = means
        .iter()
        .chain(&medians)
        .flatten()
        .fold(1.0_f64, |top, value| top.max(value.get()));
    let hovered = picked.and_then(|sample| series.points.get(sample));
    let last = series.points.len().saturating_sub(1).max(1) as f32;

    Graph {
        name: series.name,
        resource: None,
        latest: figure(per, hovered.map_or(series.mean, |one| one.mean)),
        ago: hovered.map(|one| {
            format!(
                "{}  \u{b7}  median {}  \u{b7}  {}",
                one.label,
                figure(per, one.median),
                counted(one.count, noun)
            )
        }),
        cursor: picked.map(|sample| sample as f32 / last),
        samples: series.points.len(),
        summary: format!(
            "mean {}  {}  per {bucket}",
            figure(per, series.mean),
            counted(series.count, noun)
        ),
        top: amount(per, top),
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
    #[case::together(false, &[(None, false), (None, true)])]
    #[case::by_repo(true, &[(Some("alpha"), false), (None, true), (Some("beta"), false)])]
    fn draws_a_row_per_repo_of_workspace_graphs_and_one_of_pr_graphs(
        #[case] by_repo: bool,
        #[case] expected: &[(Option<&str>, bool)],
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
        let names = |of_pr: bool| {
            if of_pr {
                vec!["Check runs per PR", "Failed runs per PR", "Reruns per PR"]
            } else {
                vec!["Check runtime per workspace", "Queue wait per workspace"]
            }
        };
        assert_eq!(
            shown,
            expected
                .iter()
                .map(|(repo, of_pr)| (*repo, names(*of_pr)))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_hovered_pr_bucket_reads_its_median_and_merged_prs() {
        let rows = panel(&perf(), false, Some((2, 6))).unwrap();
        let graph = &rows[1].graphs[0];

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
    fn an_empty_bucket_breaks_the_line() {
        let rows = panel(&perf(), false, None).unwrap();

        let lengths: Vec<usize> = rows[0].graphs[0].runs.iter().map(Vec::len).collect();
        assert_eq!(lengths, [2, 4]);
    }
}
