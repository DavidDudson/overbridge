use std::borrow::Cow;

use ob_gui_api::metrics::{size, text};
use ob_gui_api::{Resource, Token};
use ob_proto::gui::Figure;
use ob_proto::gui::perf::{Perf, PerfGraph, PerfMachine, PerfStat, PerfThresholdKind};

use crate::perf_fmt::duration;
use crate::perf_history::{age, now};
use crate::perf_usage::size;

#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    pub up: f32,
    pub label: String,
    pub label_top: f32,
}

/// One group's share of one bucket, as fractions of the plot's height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub at: usize,
    pub from: f32,
    pub to: f32,
    pub token: Token,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    pub name: Cow<'static, str>,
    pub resource: Option<Resource>,
    pub latest: String,
    pub ago: Option<String>,
    pub cursor: Option<f32>,
    pub samples: usize,
    pub summary: String,
    pub top: String,
    pub levels: Vec<Level>,
    pub runs: Vec<Vec<(f32, f32)>>,
    /// A second, muted line: the median under a mean.
    pub median: Vec<Vec<(f32, f32)>>,
    /// Draws stacked bars in place of lines, even when every bar is zero.
    pub split: bool,
    pub bars: Vec<Bar>,
}

pub(crate) type Hovered = Option<(usize, usize)>;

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

pub(crate) fn panel(perf: &Perf, hovered: Hovered) -> Option<MachinePanel> {
    let found = perf.machine.as_ref()?;
    let now = now(perf);

    Some(MachinePanel {
        graphs: graphs(found, now, hovered),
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

fn graphs(found: &PerfMachine, now: i64, hovered: Hovered) -> Vec<Graph> {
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
        .enumerate()
        .map(|(at, plot)| {
            let picked = hovered
                .filter(|(graph, sample)| *graph == at && *sample < plot.series.len())
                .map(|(_, sample)| sample);

            drawn(found, now, picked, plot)
        })
        .collect()
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a screen position needs no more than f32"
)]
fn drawn(found: &PerfMachine, now: i64, picked: Option<usize>, plot: Plot<'_>) -> Graph {
    let Plot {
        graph,
        name,
        last,
        summary,
        series,
        top,
        show,
    } = plot;
    let shown = picked.map_or(last, |sample| series.get(sample).copied().flatten());
    let steps = series.len().saturating_sub(1).max(1) as f32;

    Graph {
        name: name.into(),
        resource: match graph {
            PerfGraph::Cpu => Some(Resource::Cpu),
            PerfGraph::Memory | PerfGraph::Pressure => Some(Resource::Memory),
            PerfGraph::Gpu => Some(Resource::Gpu),
            PerfGraph::Load | PerfGraph::Unknown => None,
        },
        latest: latest(shown, show),
        ago: picked.and_then(|sample| sample_age(found, now, sample, series.len())),
        cursor: picked.map(|sample| sample as f32 / steps),
        samples: series.len(),
        summary,
        top: show(top),
        levels: labelled(
            found
                .thresholds
                .iter()
                .filter(|line| line.graph == graph)
                .map(|line| Level {
                    up: (line.at.get() / top).clamp(0.0, 1.0) as f32,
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
        runs: runs(series, top),
        median: Vec::new(),
        split: false,
        bars: Vec::new(),
    }
}

fn labelled(mut levels: Vec<Level>) -> Vec<Level> {
    let height = f32::from(size::PERF_GRAPH);
    let line = f32::from(text::CAPTION.line_height);
    let mut floor = 0.0_f32;
    let mut ceiling = height - line;
    levels.sort_by(|one, other| other.up.total_cmp(&one.up));

    let mut placed: Vec<Level> = levels
        .into_iter()
        .map(|level| {
            let at = (1.0 - level.up) * height;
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
fn sample_age(found: &PerfMachine, now: i64, sample: usize, samples: usize) -> Option<String> {
    let (from, to) = (found.from?.get(), found.to?.get());
    let middle = from + (to - from) * (sample as f64 + 0.5) / samples as f64;

    Some(format!("{} ago", age(now, middle as i64)))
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

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a screen position needs no more than f32"
)]
pub(crate) fn runs(series: &[Option<Figure>], top: f64) -> Vec<Vec<(f32, f32)>> {
    let last = series.len().saturating_sub(1).max(1) as f64;
    let mut runs: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut open = false;

    for (at, value) in series.iter().enumerate() {
        let Some(value) = value else {
            open = false;
            continue;
        };
        if !open {
            runs.push(Vec::new());
            open = true;
        }
        if let Some(run) = runs.last_mut() {
            run.push((
                (at as f64 / last) as f32,
                (value.get() / top).clamp(0.0, 1.0) as f32,
            ));
        }
    }

    runs
}

#[cfg(test)]
mod tests {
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
        let tags: Vec<Option<Resource>> = panel(&perf(), None)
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
        let shown: Vec<(Cow<'static, str>, String, String)> = panel(&perf(), None)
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
        let shown: Vec<(&str, String)> = panel(&perf(), None)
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

        assert_eq!(panel(&perf, None).unwrap().graphs[3].summary, "No data");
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

        let graphs = panel(&perf, None).unwrap().graphs;

        assert_eq!(
            (graphs[2].top.as_str(), &graphs[2].levels, &graphs[0].levels),
            (
                "8.0",
                &vec![Level {
                    label_top: 0.0,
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

        assert_eq!(tops, [0.0, 16.0, 89.0]);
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

        assert_eq!(tops, [108.0, 124.0]);
    }

    #[rstest]
    #[case::a_sample(2, "4.0", "5m ago", 0.5)]
    #[case::a_gap(3, "-", "3m ago", 0.75)]
    fn the_hovered_sample_reads_its_value_and_age(
        #[case] sample: usize,
        #[case] value: &str,
        #[case] ago: &str,
        #[case] across: f32,
    ) {
        let perf = machine_of([Some(1.0), Some(2.0), Some(4.0), None, Some(2.0)]);

        let graphs = panel(&perf, Some((2, sample))).unwrap().graphs;

        assert_eq!(
            (
                graphs[2].latest.as_str(),
                graphs[2].ago.as_deref(),
                graphs[2].cursor,
                graphs[0].cursor
            ),
            (value, Some(ago), Some(across), None)
        );
    }

    #[test]
    fn a_readable_gpu_gets_its_own_graph_and_none_gets_no_graph() {
        let names = |perf: &Perf| -> Vec<(Cow<'static, str>, Option<Resource>)> {
            let graphs = panel(perf, None).unwrap().graphs;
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

    #[test]
    fn a_bucket_with_no_sample_breaks_the_line() {
        let series = series([Some(0.0), Some(50.0), None, Some(200.0), None]);

        assert_eq!(
            runs(&series, 100.0),
            [vec![(0.0, 0.0), (0.25, 0.5)], vec![(0.75, 1.0)]]
        );
    }
}
