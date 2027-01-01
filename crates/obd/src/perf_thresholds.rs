use std::path::Path;
use std::thread;

use ob_proto::gui::Figure;
use ob_proto::gui::perf::{PerfGraph, PerfThreshold, PerfThresholdKind};
use serde_json::Value;

pub(crate) fn of(root: &Path) -> Vec<PerfThreshold> {
    let cores = thread::available_parallelism()
        .ok()
        .and_then(|count| u32::try_from(count.get()).ok())
        .map(f64::from);
    let file = root.join(ob_config::ROOT_CONFIG_FILE);
    let Ok(layers) = ob_config::load_root_layers(&file, crate::providers::PROVIDERS.vocabulary())
    else {
        return Vec::new();
    };
    let shown = file.display().to_string();
    let queue = ob_config::resolve_config(None, None, &shown, &layers, None).ok();

    thresholds(queue.as_ref(), layers.to_json(), cores)
}

fn thresholds(queue: Option<&Value>, root: &Value, cores: Option<f64>) -> Vec<PerfThreshold> {
    let on = |pointer: &str| root.pointer(pointer).and_then(Value::as_bool) != Some(false);
    let acts = on("/reclaim/enabled")
        && on("/reclaim/machine/enabled")
        && root
            .pointer("/reclaim/machine/dryRun")
            .and_then(Value::as_bool)
            != Some(true);
    let number = |found: &Value, pointer: &str| {
        found
            .pointer(pointer)
            .and_then(Value::as_f64)
            .filter(|at| *at > 0.0)
    };
    let queued = |pointer: &str| queue.and_then(|queue| number(queue, pointer));
    let slowed = |pointer: &str| number(root, pointer).filter(|_| acts);
    let percent = |at: &f64| *at <= 100.0;
    let load = queued("/checkQueue/maxLoadPercent")
        .zip(cores)
        .map(|(share, cores)| cores * share / 100.0);

    [
        (
            PerfGraph::Cpu,
            PerfThresholdKind::QueuePauses,
            queued("/checkQueue/maxCpuPercent").filter(percent),
        ),
        (
            PerfGraph::Cpu,
            PerfThresholdKind::ChecksSlow,
            slowed("/reclaim/machine/cpuLimit").filter(percent),
        ),
        (
            PerfGraph::Memory,
            PerfThresholdKind::ChecksSlow,
            slowed("/reclaim/machine/memoryPercent").filter(percent),
        ),
        (PerfGraph::Load, PerfThresholdKind::QueuePauses, load),
        (
            PerfGraph::Pressure,
            PerfThresholdKind::ChecksSlow,
            slowed("/reclaim/machine/psiMemory").filter(percent),
        ),
    ]
    .into_iter()
    .filter_map(|(graph, kind, at)| {
        at.map(|at| PerfThreshold {
            graph,
            kind,
            at: Figure::from(at),
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn shown(queue: &Value, root: &Value) -> Vec<(PerfGraph, PerfThresholdKind, f64)> {
        thresholds(Some(queue), root, Some(8.0))
            .into_iter()
            .map(|line| (line.graph, line.kind, line.at.get()))
            .collect()
    }

    fn machine(dry_run: bool) -> Value {
        json!({"reclaim": {"enabled": true, "machine": {
            "enabled": true, "dryRun": dry_run, "cpuLimit": 90, "memoryPercent": 92, "psiMemory": 0
        }}})
    }

    #[test]
    fn each_limit_lands_on_its_graph_and_load_scales_by_the_cores() {
        let queue = json!({"checkQueue": {"maxCpuPercent": 75, "maxLoadPercent": 300}});

        assert_eq!(
            shown(&queue, &machine(false)),
            [
                (PerfGraph::Cpu, PerfThresholdKind::QueuePauses, 75.0),
                (PerfGraph::Cpu, PerfThresholdKind::ChecksSlow, 90.0),
                (PerfGraph::Memory, PerfThresholdKind::ChecksSlow, 92.0),
                (PerfGraph::Load, PerfThresholdKind::QueuePauses, 24.0),
            ]
        );
    }

    #[rstest]
    #[case::dry_run(machine(true))]
    #[case::reclaim_off(json!({"reclaim": {"enabled": false}}))]
    fn a_loop_that_stops_nothing_draws_no_line_and_neither_does_a_limit_over_100(
        #[case] root: Value,
    ) {
        let queue = json!({"checkQueue": {"maxCpuPercent": 101}});

        assert_eq!(shown(&queue, &root), []);
    }

    #[test]
    fn a_root_with_no_config_file_draws_the_built_in_limits() {
        let dir = tempfile::tempdir().expect("tempdir");

        let cpu: Vec<f64> = of(dir.path())
            .into_iter()
            .filter(|line| line.graph == PerfGraph::Cpu)
            .map(|line| line.at.get())
            .collect();

        assert_eq!(cpu, [75.0, 90.0]);
    }
}
