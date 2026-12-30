use ob_gui_api::metrics::{size, text};
use ob_gui_api::{Resource, Token};
use ob_proto::gui::Figure;
use ob_proto::gui::perf::{Perf, PerfGraph, PerfMachine, PerfStat, PerfThresholdKind};

use crate::chart::{Bucket, Graph, Level, Marks, line, share, ticks};
use crate::perf_fmt::duration;
use crate::perf_history::{age, now};
use crate::perf_usage::size;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineFigure {
    pub label: &'static str,
    pub resource: Option<Resource>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MachinePanel {
    /// GPU has a graph only where one could be read.
    pub graphs: Vec<Graph>,
    pub figures: [MachineFigure; 4],
}

pub(crate) fn panel(perf: &Perf) -> Option<MachinePanel> {
    let found = perf.machine.as_ref()?;
    let now = now(perf);

    Some(MachinePanel {
        graphs: graphs(found, now),
        figures: figures(found, now),
    })
}

struct Plot<'a> {
    graph: PerfGraph,
    name: &'static str,
    last: Option<Figure>,
    summary: String,
    series: &'a [Option<Figure>],
    top: f64,
    show: fn(f64) -> String,
}

fn graphs(found: &PerfMachine, now: i64) -> Vec<Graph> {
    let gpu = found.gpu_stat.map(|stat| Plot {
        graph: PerfGraph::Gpu,
        name: "GPU",
        last: found.last_gpu,
        summary: summary(Some(stat), whole),
        series: &found.gpu,
        top: 100.0,
        show: whole,
    });
    let [cpu, memory, load, pressure] = [
        Plot {
            graph: PerfGraph::Cpu,
            name: "CPU",
            last: found.last_cpu,
            summary: summary(found.cpu_stat, whole),
            series: &found.cpu,
            top: 100.0,
            show: whole,
        },
        Plot {
            graph: PerfGraph::Memory,
            name: "Memory",
            last: found.last_mem_pct,
            summary: summary(Some(found.mem_used_pct), whole),
            series: &found.mem,
            top: 100.0,
            show: whole,
        },
        Plot {
            graph: PerfGraph::Load,
            name: "Load",
            last: found.last_load,
            summary: summary(found.load_stat, tenths),
            series: &found.load,
            top: peak(found, PerfGraph::Load, &found.load),
            show: tenths,
        },
        Plot {
            graph: PerfGraph::Pressure,
            name: "Memory pressure",
            last: found.last_stall,
            summary: peak_average(&found.stall),
            series: &found.stall,
            top: peak(found, PerfGraph::Pressure, &found.stall),
            show: whole,
        },
    ];
    [Some(cpu), Some(memory), gpu, Some(load), Some(pressure)]
        .into_iter()
        .flatten()
        .map(|plot| drawn(found, now, plot))
        .collect()
}

fn drawn(found: &PerfMachine, now: i64, plot: Plot<'_>) -> Graph {
    let Plot {
        graph,
        name,
        last,
        summary,
        series,
        top,
        show,
    } = plot;
    let resource = match graph {
        PerfGraph::Cpu => Some(Resource::Cpu),
        PerfGraph::Memory | PerfGraph::Pressure => Some(Resource::Memory),
        PerfGraph::Gpu => Some(Resource::Gpu),
        PerfGraph::Load | PerfGraph::Unknown => None,
    };
    let values = series.iter().map(|value| value.map(Figure::get));
    let token = resource.map_or(Token::Series(0), Resource::token);

    Graph {
        name: name.into(),
        resource,
        latest: latest(last, show),
        summary,
        levels: labelled(
            found
                .thresholds
                .iter()
                .filter(|line| line.graph == graph)
                .map(|line| Level {
                    up: share(line.at.get(), top),
                    label_top: 0.0,
                    label: match line.kind {
                        PerfThresholdKind::QueuePauses => {
                            format!("Queue pauses at {}", show(line.at.get()))
                        }
                        PerfThresholdKind::ChecksSlow => {
                            format!("Checks slowed at {}", show(line.at.get()))
                        }
                        PerfThresholdKind::Unknown => show(line.at.get()),
                    },
                })
                .collect(),
        ),
        ticks: ticks(top, show),
        buckets: (0..series.len())
            .map(|sample| {
                let ago = found.from.zip(found.to).map(|(from, to)| {
                    sample_age((from.get(), to.get()), now, sample, series.len())
                });

                Bucket {
                    title: ago
                        .as_ref()
                        .map_or_else(String::new, |ago| format!("{ago} ago")),
                    tick: ago.unwrap_or_default(),
                }
            })
            .collect(),
        marks: Marks::Lines,
        series: vec![line(name, token, values, top, show)],
    }
}

fn labelled(mut levels: Vec<Level>) -> Vec<Level> {
    let line = f32::from(text::CAPTION.line_height);
    // the plot sits half a caption under the graph's top and a caption over its bottom
    let top = line / 2.0;
    let height = f32::from(size::PERF_GRAPH) - top - line - 1.0;
    let mut floor = 0.0_f32;
    let mut ceiling = top + height - line;
    levels.sort_by(|one, other| other.up.total_cmp(&one.up));

    let mut placed: Vec<Level> = levels
        .into_iter()
        .map(|level| {
            let at = (1.0 - level.up).mul_add(height, top);
            let above = at - line;
            let label_top = if above >= floor { above } else { at.max(floor) };
            floor = label_top + line;

            Level { label_top, ..level }
        })
        .collect();
    for level in placed.iter_mut().rev() {
        level.label_top = level.label_top.min(ceiling);
        ceiling = level.label_top - line;
    }

    placed
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "epoch milliseconds keep their whole part in f64"
)]
pub(crate) fn sample_age(
    (from, to): (f64, f64),
    now: i64,
    sample: usize,
    samples: usize,
) -> String {
    let middle = from + (to - from) * (sample as f64 + 0.5) / samples as f64;

    age(now, middle as i64)
}

fn peak(found: &PerfMachine, graph: PerfGraph, series: &[Option<Figure>]) -> f64 {
    found
        .thresholds
        .iter()
        .filter(|line| line.graph == graph)
        .fold(highest(series).max(1.0), |top, line| top.max(line.at.get()))
}

fn figures(found: &PerfMachine, now: i64) -> [MachineFigure; 4] {
    let covered = found.covered_ms.get();
    let pressure = found.pressure_ms.get();
    let share = if covered > 0.0 {
        whole(pressure / covered * 100.0)
    } else {
        "-".to_owned()
    };

    [
        MachineFigure {
            label: "Swap used",
            resource: Some(Resource::Memory),
            text: format!(
                "avg {}, max {}",
                whole(found.swap_used_pct.avg.get()),
                whole(found.swap_used_pct.max.get())
            ),
        },
        MachineFigure {
            label: "Lowest available memory",
            resource: Some(Resource::Memory),
            text: format!(
                "{} of {}",
                size(found.mem_avail_min_kb.get()),
                size(found.mem_total_kb.get())
            ),
        },
        MachineFigure {
            label: "Time under pressure",
            resource: None,
            text: format!("{} ({share} of covered time)", duration(pressure)),
        },
        MachineFigure {
            label: "Samples covered",
            resource: None,
            text: format!(
                "{} ({} samples), last {} ago",
                duration(covered),
                found.samples,
                age(now, found.last_at)
            ),
        },
    ]
}

fn latest(value: Option<Figure>, show: fn(f64) -> String) -> String {
    value.map_or_else(|| "-".to_owned(), |value| show(value.get()))
}

fn summary(stat: Option<PerfStat>, show: fn(f64) -> String) -> String {
    stat.map_or_else(
        || "No data".to_owned(),
        |stat| {
            format!(
                "avg {}  p95 {}  max {}",
                show(stat.avg.get()),
                show(stat.p95.get()),
                show(stat.max.get())
            )
        },
    )
}

fn peak_average(series: &[Option<Figure>]) -> String {
    if series.iter().all(Option::is_none) {
        return "No data".to_owned();
    }

    format!("highest average {}", whole(highest(series)))
}

fn whole(value: f64) -> String {
    format!("{:.0}%", value.round())
}

fn tenths(value: f64) -> String {
    format!("{value:.1}")
}

fn highest(series: &[Option<Figure>]) -> f64 {
    series
        .iter()
        .flatten()
        .fold(0.0, |top, value| value.get().max(top))
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use ob_proto::gui::perf::PerfThreshold;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const PERF: &str = include_str!("../../../proto/fixtures/gui/gui-perf.full.json");

    fn perf() -> Perf {
        serde_json::from_str(PERF).unwrap()
    }

    fn series(values: [Option<f64>; 5]) -> [Option<Figure>; 5] {
        values.map(|value| value.map(Figure::from))
    }

    #[test]
    fn each_machine_graph_is_tagged_with_its_resource() {
        let tags: Vec<Option<Resource>> = panel(&perf())
            .unwrap()
            .graphs
            .into_iter()
            .map(|graph| graph.resource)
            .collect();

        assert_eq!(
            tags,
            [
                Some(Resource::Cpu),
                Some(Resource::Memory),
                None,
                Some(Resource::Memory)
            ]
        );
    }

    #[test]
    fn each_graph_reads_the_last_sample_and_the_window_figures() {
        let shown: Vec<(Cow<'static, str>, String, String)> = panel(&perf())
            .unwrap()
            .graphs
            .into_iter()
            .map(|graph| (graph.name, graph.latest, graph.summary))
            .collect();

        assert_eq!(
            shown,
            [
                (
                    "CPU".into(),
                    "2%".to_owned(),
                    "avg 1%  p95 2%  max 3%".to_owned()
                ),
                (
                    "Memory".into(),
                    "3%".to_owned(),
                    "avg 40%  p95 50%  max 60%".to_owned()
                ),
                ("Load".into(), "0.5".to_owned(), "No data".to_owned()),
                (
                    "Memory pressure".into(),
                    "0%".to_owned(),
                    "highest average 0%".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn the_figures_are_those_of_the_tui_machine_view() {
        let shown: Vec<(&str, String)> = panel(&perf())
            .unwrap()
            .figures
            .into_iter()
            .map(|row| (row.label, row.text))
            .collect();

        assert_eq!(
            shown,
            [
                ("Swap used", "avg 0%, max 0%".to_owned()),
                ("Lowest available memory", "100K of 16M".to_owned()),
                (
                    "Time under pressure",
                    "10ms (1% of covered time)".to_owned()
                ),
                (
                    "Samples covered",
                    "1.0s (2 samples), last 0s ago".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn a_machine_with_no_pressure_samples_claims_no_peak() {
        let mut perf = perf();
        perf.machine.as_mut().unwrap().stall = vec![None, None];

        assert_eq!(panel(&perf).unwrap().graphs[3].summary, "No data");
    }

    fn machine_of(values: [Option<f64>; 5]) -> Perf {
        let mut perf = perf();
        perf.at = Some(Figure::from(600_000.0));
        let machine = perf.machine.as_mut().unwrap();
        machine.load = series(values).to_vec();
        machine.from = Some(Figure::from(0.0));
        machine.to = Some(Figure::from(600_000.0));
        machine.thresholds = vec![PerfThreshold {
            graph: PerfGraph::Load,
            kind: PerfThresholdKind::QueuePauses,
            at: Figure::from(8.0),
        }];
        perf
    }

    #[test]
    fn a_level_raises_the_top_and_is_named_on_its_graph_only() {
        let perf = machine_of([Some(1.0), Some(2.0), Some(4.0), None, Some(2.0)]);

        let graphs = panel(&perf).unwrap().graphs;

        assert_eq!(
            (
                graphs[2].ticks.last().map(|tick| tick.label.as_str()),
                &graphs[2].levels,
                &graphs[0].levels
            ),
            (
                Some("8.0"),
                &vec![Level {
                    label_top: 8.0,
                    up: 1.0,
                    label: "Queue pauses at 8.0".to_owned()
                }],
                &Vec::new()
            )
        );
    }

    #[test]
    fn labels_near_the_top_drop_below_their_lines_and_never_overlap() {
        let level = |up: f32| Level {
            up,
            label: String::new(),
            label_top: 0.0,
        };

        let tops: Vec<f32> = labelled(vec![level(0.25), level(0.95), level(1.0)])
            .into_iter()
            .map(|level| level.label_top.round())
            .collect();

        assert_eq!(tops, [8.0, 24.0, 78.0]);
    }

    #[test]
    fn labels_near_the_bottom_stay_inside_the_plot() {
        let level = Level {
            up: 0.01,
            label: String::new(),
            label_top: 0.0,
        };

        let tops: Vec<f32> = labelled(vec![level.clone(), level])
            .into_iter()
            .map(|level| level.label_top.round())
            .collect();

        assert_eq!(tops, [91.0, 107.0]);
    }

    #[rstest]
    #[case::a_sample(2, "5m ago", &["4.0"])]
    #[case::a_gap(3, "3m ago", &[])]
    fn a_bucket_reads_its_value_and_age(
        #[case] sample: usize,
        #[case] ago: &str,
        #[case] values: &[&str],
    ) {
        let perf = machine_of([Some(1.0), Some(2.0), Some(4.0), None, Some(2.0)]);

        let graphs = panel(&perf).unwrap().graphs;
        let read = graphs[2].reading(sample).unwrap();

        let shown: Vec<&str> = read.rows.iter().map(|(_, _, value)| *value).collect();
        assert_eq!((read.title, shown.as_slice()), (ago, values));
    }

    #[test]
    fn a_readable_gpu_gets_its_own_graph_and_none_gets_no_graph() {
        let names = |perf: &Perf| -> Vec<(Cow<'static, str>, Option<Resource>)> {
            let graphs = panel(perf).unwrap().graphs;
            graphs
                .iter()
                .map(|graph| (graph.name.clone(), graph.resource))
                .collect()
        };
        let mut read = perf();
        let machine = read.machine.as_mut().unwrap();
        machine.gpu_stat = Some(machine.mem_used_pct);

        assert_eq!(names(&read)[2], ("GPU".into(), Some(Resource::Gpu)));
        assert_eq!(names(&read).len(), 5);
        assert!(!names(&perf()).iter().any(|(name, _)| name == "GPU"));
    }
}
