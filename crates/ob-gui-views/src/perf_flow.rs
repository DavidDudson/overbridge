//! The graph above the Cycle time and Lifecycle stages tables, over every repo or one, and above the Spawns table.

use std::collections::BTreeSet;

use ob_gui_api::Token;
use ob_proto::gui::Figure;
use ob_proto::gui::perf::{Perf, PerfCycleMetric, PerfSpentTrend, PerfTrendBucket, PerfTrends};

use crate::chart::{Bucket, Graph, Marks, line, stacked, ticks};
use crate::checks_trends::LegendEntry;
use crate::perf_fmt::duration;
use crate::perf_history::now;
use crate::perf_machine::sample_age;
use crate::perf_trends::Plot;

/// Past the reach graphs, so no two share an element id.
pub const FLOW_AT: usize = 2000;

/// The stages a stack names before the rest join as one, one short of the fills it has.
const NAMED: usize = 4;

/// One graph and what it can be narrowed to; a choice is `None` for all, and flagged when picked.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowPanel {
    pub repos: Vec<(Option<String>, bool)>,
    /// Empty where the graph has no stages to pick.
    pub stages: Vec<(Option<String>, bool)>,
    pub graph: Graph,
    pub legend: Vec<LegendEntry>,
}

fn choices<'a>(
    found: impl Iterator<Item = &'a str>,
    picked: Option<&str>,
) -> Vec<(Option<String>, bool)> {
    std::iter::once(None)
        .chain(found.map(Some))
        .map(|one| (one.map(str::to_owned), one == picked))
        .collect()
}

/// `picked` while the window still has it, else all.
fn held<'a>(found: &BTreeSet<&str>, picked: Option<&'a str>) -> Option<&'a str> {
    picked.filter(|picked| found.contains(picked))
}

fn value(bucket: &PerfTrendBucket) -> Option<f64> {
    bucket.mean_ms.map(Figure::get)
}

fn time(value: Option<Figure>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| duration(value.get()))
}

fn top(values: impl IntoIterator<Item = f64>) -> f64 {
    values.into_iter().fold(1.0_f64, f64::max)
}

const fn named(metric: PerfCycleMetric) -> Option<&'static str> {
    match metric {
        PerfCycleMetric::ToPr => Some("To PR"),
        PerfCycleMetric::ToMerge => Some("To merge"),
        PerfCycleMetric::Total => Some("Total"),
        PerfCycleMetric::Unknown => None,
    }
}

pub(crate) fn cycles(perf: &Perf, repo: Option<&str>) -> Option<FlowPanel> {
    let found = perf.trends.as_ref()?;
    let repos: BTreeSet<&str> = found
        .cycles
        .iter()
        .filter_map(|series| series.repo.as_deref())
        .collect();
    let repo = held(&repos, repo);
    let shown: Vec<_> = found
        .cycles
        .iter()
        .filter(|series| series.repo.as_deref() == repo)
        .filter_map(|series| Some((named(series.metric)?, series)))
        .collect();
    let first = shown.first()?.1;
    let top = top(shown
        .iter()
        .flat_map(|(_, series)| series.buckets.iter().filter_map(value)));
    let means: Vec<String> = shown
        .iter()
        .map(|(name, series)| format!("{name} {}", time(series.mean_ms)))
        .collect();
    let series: Vec<_> = shown
        .iter()
        .zip(0_u8..)
        .map(|((name, series), token)| {
            let values = series.buckets.iter().map(value);

            line(name, Token::Series(token), values, top, duration)
        })
        .collect();
    let graph = Graph {
        name: "Cycle time per workspace".into(),
        resource: None,
        latest: shown.last().map(|(_, series)| time(series.mean_ms))?,
        summary: format!("mean {}  per {}", means.join(", "), found.bucket),
        levels: Vec::new(),
        ticks: ticks(top, duration),
        buckets: first
            .buckets
            .iter()
            .map(|one| Bucket {
                tick: one.label.clone(),
                title: one.label.clone(),
            })
            .collect(),
        marks: Marks::Lines,
        series,
    };

    Some(FlowPanel {
        repos: choices(repos.into_iter(), repo),
        stages: Vec::new(),
        legend: graph
            .series
            .iter()
            .map(|series| LegendEntry {
                label: series.name.clone(),
                token: series.token,
            })
            .collect(),
        graph,
    })
}

/// A spawn rate as the graph and the table word it.
pub(crate) fn rate(value: f64) -> String {
    if value >= 10.0 || value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

pub(crate) fn spawns(perf: &Perf) -> Option<FlowPanel> {
    let found = perf.spawns.as_ref()?;
    let over = match perf.window.as_str() {
        "1h" => "last hour",
        "24h" => "last 24 hours",
        "7d" => "last 7 days",
        _ => "all time",
    };
    let span = (found.from.get(), found.to.get());
    let now = now(perf);
    let top = top([found.peak.get()]);
    let values = found.per_min.iter().map(|value| value.map(Figure::get));
    let buckets = (0..found.per_min.len())
        .map(|sample| {
            let ago = sample_age(span, now, sample, found.per_min.len());

            Bucket {
                title: format!("{ago} ago"),
                tick: ago,
            }
        })
        .collect();

    Some(FlowPanel {
        repos: Vec::new(),
        stages: Vec::new(),
        graph: Graph {
            name: format!("Spawns / min \u{b7} {over}").into(),
            resource: None,
            latest: rate(found.now.get()),
            summary: format!(
                "now {} \u{b7} avg {} \u{b7} peak {}",
                rate(found.now.get()),
                rate(found.avg.get()),
                rate(found.peak.get())
            ),
            levels: Vec::new(),
            ticks: ticks(top, rate),
            buckets,
            marks: Marks::Bars,
            series: vec![line("Spawns / min", Token::Series(0), values, top, rate)],
        },
        legend: Vec::new(),
    })
}

pub(crate) fn stages(perf: &Perf, repo: Option<&str>, stage: Option<&str>) -> Option<FlowPanel> {
    let found = perf.trends.as_ref()?;
    let repos: BTreeSet<&str> = found
        .spent
        .iter()
        .filter_map(|series| series.repo.as_deref())
        .collect();
    let repo = held(&repos, repo);
    let shown: Vec<&PerfSpentTrend> = found
        .spent
        .iter()
        .filter(|series| series.repo.as_deref() == repo)
        .collect();
    let stage = stage.filter(|stage| shown.iter().any(|series| series.stage == *stage));
    let (graph, legend) = match shown
        .iter()
        .find(|series| Some(series.stage.as_str()) == stage)
    {
        Some(series) => (one_stage(series, found), Vec::new()),
        None => stack(&shown, found)?,
    };

    Some(FlowPanel {
        repos: choices(repos.into_iter(), repo),
        stages: choices(shown.iter().map(|series| series.stage.as_str()), stage),
        graph,
        legend,
    })
}

fn one_stage(series: &PerfSpentTrend, found: &PerfTrends) -> Graph {
    Plot {
        name: format!("Time in {} per workspace", series.stage).into(),
        mean: series.mean_ms,
        count: series.count,
        buckets: &series.buckets,
    }
    .graph(&found.bucket)
}

/// All its time in the window.
fn weight(series: &PerfSpentTrend) -> f64 {
    series.mean_ms.map_or(0.0, Figure::get) * f64::from(u32::try_from(series.count).unwrap_or(0))
}

/// Every stage stacked: the biggest by name, in lifecycle order, and the rest as one.
fn stack(shown: &[&PerfSpentTrend], found: &PerfTrends) -> Option<(Graph, Vec<LegendEntry>)> {
    let first = shown.first()?;
    let mut ranked: Vec<&PerfSpentTrend> = shown.to_vec();
    ranked.sort_by(|one, other| weight(other).total_cmp(&weight(one)));
    let room = if shown.len() > NAMED + 1 {
        NAMED
    } else {
        shown.len()
    };
    let big: BTreeSet<&str> = ranked
        .iter()
        .take(room)
        .map(|series| series.stage.as_str())
        .collect();
    let (named, rest): (Vec<&PerfSpentTrend>, Vec<&PerfSpentTrend>) = shown
        .iter()
        .copied()
        .partition(|series| big.contains(series.stage.as_str()));
    let buckets = first.buckets.len();
    let at = |series: &PerfSpentTrend, at: usize| series.buckets.get(at).and_then(value);
    let other = (!rest.is_empty()).then(|| {
        let values = (0..buckets)
            .map(|bucket| {
                rest.iter()
                    .filter_map(|series| at(series, bucket))
                    .reduce(|sum, one| sum + one)
            })
            .collect::<Vec<_>>();

        ("Other".to_owned(), values)
    });
    let groups: Vec<(String, Token, Vec<Option<f64>>)> = named
        .iter()
        .map(|series| {
            let values = (0..buckets).map(|bucket| at(series, bucket)).collect();

            (series.stage.clone(), values)
        })
        .chain(other)
        .zip(0_u8..)
        .map(
            |((name, values), token): ((String, Vec<Option<f64>>), u8)| {
                let values = values
                    .into_iter()
                    .map(|value| value.filter(|value| *value > 0.0))
                    .collect();

                (name, Token::Series(token), values)
            },
        )
        .collect();
    let totals: Vec<Option<f64>> = (0..buckets)
        .map(|bucket| {
            shown
                .iter()
                .filter_map(|series| at(series, bucket))
                .reduce(|sum, one| sum + one)
        })
        .collect();
    let top = top(totals.iter().flatten().copied());
    let mean = duration(
        shown
            .iter()
            .filter_map(|series| series.mean_ms)
            .map(Figure::get)
            .sum(),
    );
    let legend = groups
        .iter()
        .map(|(name, token, _)| LegendEntry {
            label: name.clone(),
            token: *token,
        })
        .collect();
    let graph = Graph {
        name: "Time in each stage per workspace".into(),
        resource: None,
        latest: mean.clone(),
        summary: format!("mean {mean}  per {}", found.bucket),
        levels: Vec::new(),
        ticks: ticks(top, duration),
        buckets: first
            .buckets
            .iter()
            .zip(&totals)
            .map(|(one, total)| Bucket {
                tick: one.label.clone(),
                title: format!(
                    "{}  \u{b7}  mean {}  \u{b7}  {} ended",
                    one.label,
                    total.map_or_else(|| "-".to_owned(), duration),
                    one.count
                ),
            })
            .collect(),
        marks: Marks::Bars,
        series: stacked(groups, buckets, top, duration),
    };

    Some((graph, legend))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;

    fn spent(stage: &str, repo: Option<&str>, ms: u32) -> Value {
        json!({"stage": stage, "repo": repo, "meanMs": ms, "count": 1,
               "buckets": [{"startMs": 0, "label": "d", "meanMs": ms, "count": 1}]})
    }

    fn perf(spent: &[Value]) -> Perf {
        let mut perf: Value = serde_json::from_str(include_str!(
            "../../../proto/fixtures/gui/gui-perf.full.json"
        ))
        .expect("fixture");
        perf["trends"] = json!({"bucket": "1d", "series": [], "spent": spent});
        serde_json::from_value(perf).expect("perf")
    }

    fn legend(panel: &FlowPanel) -> Vec<&str> {
        panel.legend.iter().map(|one| one.label.as_str()).collect()
    }

    #[rstest]
    #[case::five_fit(5, &["a", "b", "c", "d", "e"])]
    #[case::the_smallest_join(6, &["c", "d", "e", "f", "Other"])]
    fn the_stack_names_the_biggest_stages(#[case] stages: usize, #[case] names: &[&str]) {
        let found: Vec<Value> = ["a", "b", "c", "d", "e", "f"]
            .into_iter()
            .zip(1..)
            .take(stages)
            .map(|(stage, minutes): (&str, u32)| spent(stage, None, minutes.saturating_mul(60_000)))
            .collect();

        let panel = super::stages(&perf(&found), None, None).expect("panel");

        assert_eq!(legend(&panel), names);
    }

    #[rstest]
    #[case::a_repo_with_data(Some("api"), "2m00s")]
    #[case::a_repo_the_window_lost(Some("gone"), "1m00s")]
    fn a_repo_narrows_the_graph(#[case] repo: Option<&str>, #[case] mean: &str) {
        let found = [
            spent("plan", None, 60_000),
            spent("plan", Some("api"), 120_000),
        ];

        let panel = stages(&perf(&found), repo, Some("plan")).expect("panel");

        assert_eq!(panel.graph.latest, mean);
    }
}
