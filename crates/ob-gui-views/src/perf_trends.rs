//! The Trends view: what ended workspaces took, bucket by bucket.

use std::borrow::Cow;
use std::collections::BTreeSet;

use ob_proto::gui::Figure;
use ob_proto::gui::perf::{Perf, PerfTrendBucket, PerfTrendMetric};

use crate::perf_fmt::duration;
use crate::perf_machine::{Graph, Hovered, runs};

/// One repo's graphs, or every repo's together.
#[derive(Debug, Clone, PartialEq)]
pub struct TrendRow {
    pub repo: Option<String>,
    /// A hovered graph is named by its place across every row.
    pub graphs: Vec<Graph>,
}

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

pub(crate) fn panel(perf: &Perf, by_repo: bool, hovered: Hovered) -> Option<Vec<TrendRow>> {
    let found = perf.trends.as_ref()?;
    let shown = found
        .series
        .iter()
        .filter(|series| series.repo.is_some() == by_repo);
    let graphs = shown.enumerate().map(|(at, series)| {
        let picked = picked(hovered, at, series.buckets.len());
        let name = match series.metric {
            PerfTrendMetric::Queue => "Queue wait per workspace",
            PerfTrendMetric::Run | PerfTrendMetric::Unknown => "Check runtime per workspace",
        };
        let plot = Plot {
            name: name.into(),
            mean: series.mean_ms,
            count: series.count,
            buckets: &series.buckets,
        };

        (series.repo.clone(), plot.graph(&found.bucket, picked))
    });
    let rows = graphs.fold(Vec::<TrendRow>::new(), |mut rows, (repo, graph)| {
        match rows.last_mut() {
            Some(row) if row.repo == repo => row.graphs.push(graph),
            _ => rows.push(TrendRow {
                repo,
                graphs: vec![graph],
            }),
        }
        rows
    });

    (!rows.is_empty()).then_some(rows)
}

fn workspaces(count: i64) -> String {
    let plural = if count == 1 { "" } else { "s" };

    format!("{count} workspace{plural}")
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

impl Plot<'_> {
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "a screen position needs no more than f32"
    )]
    fn graph(self, bucket: &str, picked: Option<usize>) -> Graph {
        let means: Vec<Option<Figure>> = self.buckets.iter().map(|one| one.mean_ms).collect();
        let top = means
            .iter()
            .flatten()
            .fold(1.0_f64, |top, value| top.max(value.get()));
        let hovered = picked.and_then(|sample| self.buckets.get(sample));
        let last = self.buckets.len().saturating_sub(1).max(1) as f32;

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
            cursor: picked.map(|sample| sample as f32 / last),
            samples: self.buckets.len(),
            summary: format!(
                "mean {}  {}  per {bucket}",
                time(self.mean),
                workspaces(self.count)
            ),
            top: duration(top),
            levels: Vec::new(),
            runs: runs(&means, top),
            split: false,
            bars: Vec::new(),
        }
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
                    row.graphs.iter().map(|graph| graph.name.as_ref()).collect(),
                )
            })
            .collect();
        let both = || vec!["Check runtime per workspace", "Queue wait per workspace"];
        assert_eq!(
            shown,
            repos.iter().map(|repo| (*repo, both())).collect::<Vec<_>>()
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
        let rows = panel(&perf(), false, None).unwrap();

        let lengths: Vec<usize> = rows[0].graphs[0].runs.iter().map(Vec::len).collect();
        assert_eq!(lengths, [2, 4]);
    }
}
