use ob_gui_api::Resource;
use ob_proto::gui::Figure;
use ob_proto::gui::checks::Trends;
use ob_table::duration_text;

use crate::perf_history::age;
use crate::perf_machine::{Graph, Hovered, runs};
use crate::perf_usage::size;

struct Plot<'a> {
    name: &'static str,
    resource: Option<Resource>,
    series: &'a [Option<Figure>],
    show: fn(f64) -> String,
}

fn cores(value: f64) -> String {
    format!("{value:.1} cores")
}

fn bytes(value: f64) -> String {
    size(value / 1024.0)
}

fn count(value: f64) -> String {
    format!("{value:.1}")
}

fn millis(value: f64) -> String {
    duration_text(format!("{value:.0}").parse().unwrap_or(0))
}

pub(crate) fn graphs(found: &Trends, hovered: Hovered) -> [Graph; 4] {
    let plots = [
        Plot {
            name: "CPU",
            resource: Some(Resource::Cpu),
            series: &found.cpu,
            show: cores,
        },
        Plot {
            name: "Memory",
            resource: Some(Resource::Memory),
            series: &found.memory,
            show: bytes,
        },
        Plot {
            name: "Queue depth",
            resource: None,
            series: &found.waiting,
            show: count,
        },
        Plot {
            name: "Run time",
            resource: None,
            series: &found.run_ms,
            show: millis,
        },
    ];
    let mut places = 0_usize..;

    plots.map(|plot| {
        let at = places.next();
        let picked = hovered
            .filter(|(graph, sample)| Some(*graph) == at && *sample < plot.series.len())
            .map(|(_, sample)| sample);

        graph(found, &plot, picked)
    })
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a screen position needs no more than f32, and epoch milliseconds keep their whole part"
)]
fn graph(found: &Trends, plot: &Plot<'_>, picked: Option<usize>) -> Graph {
    let Plot {
        name,
        resource,
        series,
        show,
    } = *plot;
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
        name,
        resource,
        latest: shown.map_or_else(|| "-".to_owned(), |value| show(value.get())),
        ago: picked.map(|at| {
            let share = (at as f64 + 0.5) / samples as f64;
            let middle = found.to.saturating_sub(found.from) as f64 * share;

            format!(
                "{} ago",
                age(found.to, found.from.saturating_add(middle as i64))
            )
        }),
        cursor: picked.map(|at| at as f32 / samples.saturating_sub(1).max(1) as f32),
        samples,
        summary,
        top: show(top),
        levels: Vec::new(),
        runs: runs(series, top),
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
        let tags = graphs(&trends(), None).map(|graph| graph.resource);

        assert_eq!(
            tags,
            [Some(Resource::Cpu), Some(Resource::Memory), None, None]
        );
    }

    #[test]
    fn each_graph_says_its_last_value_and_its_window_figures() {
        let shown = graphs(&trends(), None).map(|graph| (graph.latest, graph.summary));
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

    #[test]
    fn a_hovered_sample_replaces_the_last_value() {
        let [cpu, ..] = graphs(&trends(), Some((0, 0)));

        assert_eq!(
            (cpu.latest, cpu.ago),
            ("1.0 cores".to_owned(), Some("3m ago".to_owned()))
        );
    }
}
