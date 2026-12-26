use ob_proto::gui::Figure;
use ob_proto::gui::perf::{Perf, PerfMachine, PerfStat};

use crate::perf_fmt::duration;
use crate::perf_history::{age, now};
use crate::perf_usage::size;

#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    pub name: &'static str,
    pub latest: String,
    pub summary: String,
    pub top: String,
    pub runs: Vec<Vec<(f32, f32)>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineFigure {
    pub label: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MachinePanel {
    pub graphs: [Graph; 4],
    pub figures: [MachineFigure; 4],
}

pub(crate) fn panel(perf: &Perf) -> Option<MachinePanel> {
    let found = perf.machine.as_ref()?;

    Some(MachinePanel {
        graphs: graphs(found),
        figures: figures(found, now(perf)),
    })
}

fn graphs(found: &PerfMachine) -> [Graph; 4] {
    let load_top = peak(&found.load);
    let stall_top = peak(&found.stall);

    [
        Graph {
            name: "CPU",
            latest: latest(found.last_cpu, whole),
            summary: summary(found.cpu_stat, whole),
            top: whole(100.0),
            runs: runs(&found.cpu, 100.0),
        },
        Graph {
            name: "Memory",
            latest: latest(found.last_mem_pct, whole),
            summary: summary(Some(found.mem_used_pct), whole),
            top: whole(100.0),
            runs: runs(&found.mem, 100.0),
        },
        Graph {
            name: "Load",
            latest: latest(found.last_load, tenths),
            summary: summary(found.load_stat, tenths),
            top: tenths(load_top),
            runs: runs(&found.load, load_top),
        },
        Graph {
            name: "Memory pressure",
            latest: latest(found.last_stall, whole),
            summary: peak_average(&found.stall),
            top: whole(stall_top),
            runs: runs(&found.stall, stall_top),
        },
    ]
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
            text: format!(
                "avg {}, max {}",
                whole(found.swap_used_pct.avg.get()),
                whole(found.swap_used_pct.max.get())
            ),
        },
        MachineFigure {
            label: "Lowest available memory",
            text: format!(
                "{} of {}",
                size(found.mem_avail_min_kb.get()),
                size(found.mem_total_kb.get())
            ),
        },
        MachineFigure {
            label: "Time under pressure",
            text: format!("{} ({share} of covered time)", duration(pressure)),
        },
        MachineFigure {
            label: "Samples covered",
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
        || "no data".to_owned(),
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
        return "no data".to_owned();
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

fn peak(series: &[Option<Figure>]) -> f64 {
    highest(series).max(1.0)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a screen position needs no more than f32"
)]
fn runs(series: &[Option<Figure>], top: f64) -> Vec<Vec<(f32, f32)>> {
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
    use pretty_assertions::assert_eq;

    use super::*;

    const PERF: &str = include_str!("../../../proto/fixtures/gui/gui-perf.full.json");

    fn perf() -> Perf {
        serde_json::from_str(PERF).unwrap()
    }

    fn series(values: [Option<f64>; 5]) -> [Option<Figure>; 5] {
        values.map(|value| value.map(Figure::from))
    }

    #[test]
    fn each_graph_reads_the_last_sample_and_the_window_figures() {
        let shown: Vec<(&str, String, String)> = panel(&perf())
            .unwrap()
            .graphs
            .into_iter()
            .map(|graph| (graph.name, graph.latest, graph.summary))
            .collect();

        assert_eq!(
            shown,
            [
                ("CPU", "2%".to_owned(), "avg 1%  p95 2%  max 3%".to_owned()),
                (
                    "Memory",
                    "3%".to_owned(),
                    "avg 40%  p95 50%  max 60%".to_owned()
                ),
                ("Load", "0.5".to_owned(), "no data".to_owned()),
                (
                    "Memory pressure",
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

        assert_eq!(panel(&perf).unwrap().graphs[3].summary, "no data");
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
