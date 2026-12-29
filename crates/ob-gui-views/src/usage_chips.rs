//! A workspace's usage as the agent header shows it: a chip per measure, and the popover's graphs and process list.

use ob_gui_api::{Resource, Token};
use ob_proto::gui::perf::{PerfProc, PerfProcGroup, PerfProcPoint};

use crate::chart::{Bucket, Graph, Marks, line, ticks};
use crate::perf_procs::{cpu_text, memory_text};

/// Process rows the popover lists before it only counts the rest.
const MOST_ROWS: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heat {
    Normal,
    Attention,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    Cpu,
    Memory,
    Gpu,
    Procs,
}

impl Measure {
    /// `None` for the process count, which is no machine resource.
    #[must_use]
    pub const fn resource(self) -> Option<Resource> {
        match self {
            Self::Cpu => Some(Resource::Cpu),
            Self::Memory => Some(Resource::Memory),
            Self::Gpu => Some(Resource::Gpu),
            Self::Procs => None,
        }
    }

    /// Where `attention` and `high` start: CPU in percent of one core, memory in KB, GPU in percent, processes by count.
    const fn levels(self) -> (f64, f64) {
        const GIB: f64 = 1024.0 * 1024.0;

        match self {
            Self::Cpu => (200.0, 400.0),
            Self::Memory => (4.0 * GIB, 8.0 * GIB),
            Self::Gpu => (70.0, 90.0),
            Self::Procs => (50.0, 150.0),
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Gpu => "GPU",
            Self::Procs => "Processes",
        }
    }

    fn heat(self, value: f64) -> Heat {
        let (attention, high) = self.levels();
        if value >= high {
            Heat::High
        } else if value >= attention {
            Heat::Attention
        } else {
            Heat::Normal
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageChip {
    pub measure: Measure,
    pub text: String,
    pub heat: Heat,
}

fn chip(measure: Measure, value: f64, text: String) -> UsageChip {
    UsageChip {
        measure,
        text,
        heat: measure.heat(value),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageGraph {
    pub measure: Measure,
    /// The newest value.
    pub text: String,
    pub heat: Heat,
    pub graph: Graph,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessLine {
    pub depth: u16,
    pub label: String,
    pub figures: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageDetail {
    /// CPU and memory, then GPU where it is read.
    pub graphs: Vec<UsageGraph>,
    pub processes: Vec<ProcessLine>,
    pub more: usize,
    pub subagents: Vec<String>,
}

#[must_use]
pub fn usage_chips(group: &PerfProcGroup) -> Vec<UsageChip> {
    let cpu = group.cpu_pct.get();
    let memory = group.rss_kb.get();
    let counted = u32::try_from(group.procs).unwrap_or(u32::MAX);

    let gpu = group
        .gpu_pct
        .map(|share| chip(Measure::Gpu, share.get(), cpu_text(share.get())));

    [
        chip(Measure::Cpu, cpu, cpu_text(cpu)),
        chip(Measure::Memory, memory, memory_text(memory)),
    ]
    .into_iter()
    .chain(gpu)
    .chain([chip(
        Measure::Procs,
        f64::from(counted),
        group.procs.to_string(),
    )])
    .collect()
}

/// The top is the largest sample, never under `floor`, so a quiet workspace draws low.
fn graph(measure: Measure, samples: &[f64], floor: f64, text: fn(f64) -> String) -> UsageGraph {
    let latest = samples.last().copied().unwrap_or_default();
    let top = samples.iter().copied().fold(floor, f64::max);
    let buckets = (0..samples.len())
        .rev()
        .map(|ago| Bucket {
            tick: String::new(),
            title: match ago {
                0 => "latest".to_owned(),
                1 => "1 sample ago".to_owned(),
                more => format!("{more} samples ago"),
            },
        })
        .collect();
    let token = measure.resource().map_or(Token::Series(0), Resource::token);
    let values = samples.iter().map(|value| Some(*value));

    UsageGraph {
        measure,
        text: text(latest),
        heat: measure.heat(latest),
        graph: Graph {
            name: "usage".into(),
            resource: measure.resource(),
            latest: text(latest),
            summary: String::new(),
            levels: Vec::new(),
            ticks: ticks(top, text),
            buckets,
            marks: Marks::Lines,
            series: vec![line(measure.label(), token, values, top, text)],
        },
    }
}

fn processes<'a>(found: &'a [PerfProc], depth: u16) -> Box<dyn Iterator<Item = ProcessLine> + 'a> {
    Box::new(found.iter().flat_map(move |process| {
        let line = ProcessLine {
            depth,
            label: process
                .label
                .chars()
                .filter(|ch| !ch.is_control())
                .collect(),
            figures: format!(
                "{}  {}{}",
                cpu_text(process.cpu_pct.get()),
                memory_text(process.rss_kb.get()),
                process.gpu_pct.map_or_else(String::new, |share| format!(
                    "  GPU {}",
                    cpu_text(share.get())
                ))
            ),
        };

        std::iter::once(line).chain(processes(&process.children, depth.saturating_add(1)))
    }))
}

#[must_use]
pub fn usage_detail(group: &PerfProcGroup) -> UsageDetail {
    let samples = |of: fn(&PerfProcPoint) -> f64, now: f64| -> Vec<f64> {
        if group.series.is_empty() {
            vec![now]
        } else {
            group.series.iter().map(of).collect()
        }
    };
    let cpu = samples(|at| at.cpu_pct.get(), group.cpu_pct.get());
    let memory = samples(|at| at.rss_kb.get(), group.rss_kb.get());
    let all: Vec<ProcessLine> = processes(&group.roots, 0).collect();
    let more = all.len().saturating_sub(MOST_ROWS);

    UsageDetail {
        graphs: [
            graph(Measure::Cpu, &cpu, 100.0, cpu_text),
            graph(Measure::Memory, &memory, 1024.0 * 1024.0, memory_text),
        ]
        .into_iter()
        .chain(group.gpu_pct.map(|now| {
            let read: Vec<f64> = group
                .series
                .iter()
                .filter_map(|at| at.gpu_pct)
                .map(ob_proto::gui::Figure::get)
                .collect();
            let read = if read.is_empty() {
                vec![now.get()]
            } else {
                read
            };
            graph(Measure::Gpu, &read, 100.0, cpu_text)
        }))
        .collect(),
        processes: all.into_iter().take(MOST_ROWS).collect(),
        more,
        subagents: group
            .subagents
            .iter()
            .map(|agent| agent.kind.chars().filter(|ch| !ch.is_control()).collect())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_read_gpu_adds_a_chip_a_graph_and_a_process_figure() {
        let found = group(
            10.0,
            1024,
            1,
            &json!({
                "gpuPct": 95.0,
                "roots": [{
                    "pid": 1, "comm": "a", "label": "a", "cpuPct": 10, "rssKb": 1024,
                    "gpuPct": 95, "children": [],
                }],
            }),
        );

        let chip = usage_chips(&found).remove(2);
        let detail = usage_detail(&found);

        assert_eq!(
            (chip.measure, chip.text.as_str(), chip.heat),
            (Measure::Gpu, "95%", Heat::High)
        );
        assert_eq!(detail.graphs[2].text, "95%");
        assert_eq!(detail.processes[0].figures, "10%  1M  GPU 95%");
    }

    fn group(cpu: f64, kb: u64, procs: u64, more: &Value) -> PerfProcGroup {
        let mut found = json!({
            "name": "w", "kind": "workspace", "urgent": false, "procs": procs,
            "cpuPct": cpu, "rssKb": kb, "roots": [], "subagents": [],
        });
        if let (Some(into), Some(from)) = (found.as_object_mut(), more.as_object()) {
            into.extend(from.clone());
        }
        serde_json::from_value(found).unwrap()
    }

    #[test]
    fn each_chip_heats_at_its_own_levels() {
        use Heat::{Attention, High, Normal};

        const GIB: u64 = 1024 * 1024;
        let cases = [
            (199.0, 4 * GIB - 1, 49, [Normal, Normal, Normal]),
            (200.0, 4 * GIB, 50, [Attention, Attention, Attention]),
            (400.0, 8 * GIB, 150, [High, High, High]),
        ];
        for (cpu, kb, procs, want) in cases {
            let heats: Vec<Heat> = usage_chips(&group(cpu, kb, procs, &json!({})))
                .iter()
                .map(|chip| chip.heat)
                .collect();

            assert_eq!(heats, want);
        }
    }

    #[test]
    fn a_graph_scales_to_its_largest_sample_but_never_below_its_floor() {
        let series = json!({"series": [
            {"cpuPct": 50, "rssKb": 524_288},
            {"cpuPct": 200, "rssKb": 524_288},
            {"cpuPct": 100, "rssKb": 524_288},
        ]});
        let graphs = usage_detail(&group(100.0, 524_288, 1, &series)).graphs;
        let [cpu, memory] = &*graphs else {
            panic!("two graphs without a GPU: {graphs:?}");
        };

        let ups = |found: &UsageGraph| -> Vec<f32> {
            found.graph.series[0]
                .points
                .iter()
                .flatten()
                .map(|point| point.up)
                .collect()
        };
        assert_eq!(ups(cpu), [0.25, 1.0, 0.5]);
        assert_eq!(cpu.text, "100%");
        assert_eq!(
            cpu.graph.ticks.last().map(|tick| tick.label.as_str()),
            Some("200%")
        );
        assert_eq!(ups(memory), [0.5, 0.5, 0.5]);
    }

    #[test]
    fn the_process_tree_is_indented_and_cut() {
        let proc = |label: &str, children: Value| {
            json!({"pid": 1, "comm": "c", "label": label, "cpuPct": 1, "rssKb": 2048,
                   "elapsedSeconds": 1, "children": children})
        };
        let children: Vec<Value> = (0..13)
            .map(|at| proc(&format!("t{at}\u{1b}"), json!([])))
            .collect();
        let found = json!({"roots": [proc("claude", json!(children))]});
        let detail = usage_detail(&group(1.0, 1, 14, &found));
        let lines: Vec<(u16, &str)> = detail
            .processes
            .iter()
            .map(|line| (line.depth, line.label.as_str()))
            .collect();

        assert_eq!(lines.first().copied(), Some((0, "claude")));
        assert_eq!(lines.get(1).copied(), Some((1, "t0")));
        assert_eq!((lines.len(), detail.more), (12, 2));
    }
}
