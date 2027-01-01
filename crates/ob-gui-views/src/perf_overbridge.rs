//! The overbridge group of the Perf tab: obd's process as graphs, its routes and the CLI's commands as tables.

use ob_gui_api::{Resource, Token};
use ob_proto::gui::Figure;
use ob_proto::gui::perf::{Perf, PerfDaemon, PerfStat, PerfTimed};

use crate::chart::{Bucket, Graph, Marks, line, ticks};
use crate::perf_fmt::duration;
use crate::perf_history::now;
use crate::perf_machine::{MachineFigure, MachinePanel, sample_age};

fn percent(value: f64) -> String {
    format!("{value:.1}%")
}

fn megabytes(value: f64) -> String {
    format!("{:.0} MB", value / (1024.0 * 1024.0))
}

struct Plot<'a> {
    name: &'static str,
    resource: Resource,
    series: &'a [Option<Figure>],
    stat: PerfStat,
    last: Figure,
    show: fn(f64) -> String,
}

fn graph(found: &PerfDaemon, now: i64, plot: &Plot<'_>) -> Graph {
    let Plot {
        name,
        resource,
        series,
        stat,
        last,
        show,
    } = *plot;
    let top = stat.max.get().max(1.0);
    let buckets = (0..series.len())
        .map(|sample| {
            let span = (found.from.get(), found.to.get());
            let ago = sample_age(span, now, sample, series.len());

            Bucket {
                title: format!("{ago} ago"),
                tick: ago,
            }
        })
        .collect();
    let values = series.iter().map(|value| value.map(Figure::get));

    Graph {
        name: name.into(),
        resource: Some(resource),
        latest: show(last.get()),
        summary: format!(
            "avg {} \u{b7} p95 {} \u{b7} max {}",
            show(stat.avg.get()),
            show(stat.p95.get()),
            show(stat.max.get())
        ),
        levels: Vec::new(),
        ticks: ticks(top, show),
        buckets,
        marks: Marks::Lines,
        series: vec![line(name, resource.token(), values, top, show)],
    }
}

fn figure(label: &'static str, text: Option<String>) -> MachineFigure {
    MachineFigure {
        label,
        resource: None,
        text: text.unwrap_or_else(|| "-".to_owned()),
    }
}

/// obd's CPU and memory over the window.
pub(crate) fn daemon(perf: &Perf) -> Option<MachinePanel> {
    let found = perf.overbridge.as_ref()?.daemon.as_ref()?;
    // the daemon's series ends when this reply was made, later than the held history
    let now = perf.controls_at.unwrap_or_else(|| now(perf));
    let plots = [
        Plot {
            name: "obd CPU",
            resource: Resource::Cpu,
            series: &found.cpu,
            stat: found.cpu_stat,
            last: found.last_cpu,
            show: percent,
        },
        Plot {
            name: "obd memory",
            resource: Resource::Memory,
            series: &found.rss_bytes,
            stat: found.rss_stat,
            last: found.last_rss_bytes,
            show: megabytes,
        },
    ];

    Some(MachinePanel {
        graphs: plots.iter().map(|plot| graph(found, now, plot)).collect(),
        figures: [
            figure("Threads", found.threads.map(|count| count.to_string())),
            figure(
                "Open files",
                found.open_files.map(|count| count.to_string()),
            ),
            figure("Up", Some(duration(found.uptime_ms.get()))),
            figure("Samples", Some(found.samples.to_string())),
        ],
    })
}

/// The rows of one of the two tables; none before obd has sent them.
pub(crate) fn routes(perf: &Perf) -> &[PerfTimed] {
    perf.overbridge
        .as_ref()
        .map_or(&[], |found| found.requests.as_slice())
}

pub(crate) fn commands(perf: &Perf) -> &[PerfTimed] {
    perf.overbridge
        .as_ref()
        .and_then(|found| found.commands.as_deref())
        .unwrap_or_default()
}

pub(crate) const fn failed_token(errors: i64) -> Token {
    if errors > 0 {
        Token::StatusFailed
    } else {
        Token::InkMuted
    }
}
