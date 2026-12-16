//! Cost of one reclaim pass's decisions and state files: `plan_reclaim` and `plan_pressure` over the recorded five-group snapshot, then
//! `reclaim.json` and `pressure.json` written, with the process's resident memory. The TypeScript twin is `tools/bench-reclaim.ts`; both run
//! the same inputs. Run: `cargo run --release -p obd --example reclaim_bench`.
#![allow(
    clippy::print_stdout,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a bench prints its numbers and may panic on a broken setup"
)]

use std::time::Instant;

use ob_proc::usage::UsageGroup;
use obd::pressure::{Candidates, MachineConfig, PressureInput, plan_pressure};
use obd::pressure_state::{PressureState, write_pressure, write_reclaim};
use obd::reclaim::{Machine, ReclaimConfig, ReclaimInput, ReclaimState, plan_reclaim};
use obd::usage_record::MachineSample;

const WARMUP: usize = 200;
const COUNT: usize = 2_000;

fn rss_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("VmRSS:"))
                .and_then(|value| value.split_whitespace().next().map(str::to_owned))
        })
        .and_then(|count| count.parse().ok())
        .unwrap_or(0)
}

fn rank(ws: &str) -> usize {
    match ws {
        "top" => 0,
        "mid" => 1,
        _ => 2,
    }
}

fn main() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../../proto/fixtures/reclaim/cases.json"))
            .expect("fixture");
    let input = &fixture["reclaim"][0]["input"];
    let groups: Vec<UsageGroup> = serde_json::from_value(input["groups"].clone()).expect("groups");
    let config: ReclaimConfig = serde_json::from_value(input["config"].clone()).expect("config");
    let machine_config: &MachineConfig = &config.machine;
    let sample: MachineSample =
        serde_json::from_value(fixture["pressure"][2]["input"]["sample"].clone()).expect("sample");
    let machine = Machine {
        cores: 4,
        mem_kb: 16_000_000.0,
    };
    let meta = std::env::temp_dir().join(format!("reclaim-bench-{}", std::process::id()));
    std::fs::create_dir_all(&meta).expect("meta dir");
    let before = rss_kib();

    let mut reclaim_state = ReclaimState::default();
    let mut pressure_state = PressureState {
        hot: 3,
        ..PressureState::default()
    };
    let mut times = Vec::with_capacity(COUNT);
    for index in 0..WARMUP + COUNT {
        let time = Instant::now();
        let now = (index as f64).mul_add(20_000.0, 5_000_000.0);
        let plan = plan_reclaim(&ReclaimInput {
            groups: &groups,
            machine,
            cpu_measured: true,
            config: &config,
            state: &reclaim_state,
            now,
        });
        let ladder = plan_pressure(&PressureInput {
            candidates: Candidates {
                groups: &groups,
                machine,
                class_rank: &rank,
                class_count: 3,
                config: machine_config,
            },
            pausable: None,
            idle: None,
            sample: &sample,
            state: &pressure_state,
            now,
        });
        write_reclaim(&meta, &plan.state).expect("write reclaim");
        write_pressure(&meta, &ladder.state).expect("write pressure");
        reclaim_state = plan.state;
        // a pass never ends in a kill here: keep the ladder at the same rung so every pass does the same work
        pressure_state = PressureState {
            hot: 3,
            ..PressureState::default()
        };
        if index >= WARMUP {
            times.push(time.elapsed().as_secs_f64() * 1e6);
        }
    }
    times.sort_by(f64::total_cmp);
    let pick = |item: f64| times[((times.len() as f64) * item) as usize - 1];
    println!(
        "reclaim pass decisions + state files: p50 {:.0} us, p95 {:.0} us, max {:.0} us over {COUNT}; rss {} KiB (+{} KiB)",
        pick(0.5),
        pick(0.95),
        times[times.len() - 1],
        rss_kib(),
        rss_kib().saturating_sub(before),
    );
    let _removed = std::fs::remove_dir_all(&meta).is_ok();
}
