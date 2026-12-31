//! Cost of one reclaim pass's decisions and state files: `reclaim::plan` and `pressure::plan` over the recorded five-group snapshot, then
//! `reclaim.json` written, with the process's resident memory. Run: `cargo run --release -p ob-machine --example reclaim_bench`.
use std::io::Write as _;
use std::time::Instant;

use num_traits::ToPrimitive as _;

use ob_machine::pressure::{self, Candidates, MachineConfig};
use ob_machine::pressure_state::{PressureState, write_pressure, write_reclaim};
use ob_machine::reclaim::{self, Machine};
use ob_machine::usage_record::MachineSample;
use ob_proc::usage;

const PROVIDERS: ob_provider::Registry = ob_provider::Registry::new(&[
    ob_provider_rust::PROVIDER,
    ob_provider_nx::PROVIDER,
    ob_provider_typescript::PROVIDER,
]);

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

fn pick(times: &[f64], share: f64) -> Result<f64, Box<dyn std::error::Error>> {
    let len = f64::from(u32::try_from(times.len())?);
    let at = (len * share).to_usize().ok_or("index")?.saturating_sub(1);
    Ok(*times.get(at).ok_or("no sample")?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../../proto/fixtures/reclaim/cases.json"))?;
    let input = fixture.pointer("/reclaim/0/input").ok_or("input")?;
    let groups: Vec<usage::Group> = serde_json::from_value(input["groups"].clone())?;
    let config: reclaim::Config = serde_json::from_value(input["config"].clone())?;
    let machine_config: &MachineConfig = &config.machine;
    let sample: MachineSample = serde_json::from_value(
        fixture
            .pointer("/pressure/2/input/sample")
            .cloned()
            .ok_or("sample")?,
    )?;
    let machine = Machine {
        cores: 4,
        mem_kb: 16_000_000.0,
    };
    let meta = std::env::temp_dir().join(format!("reclaim-bench-{}", std::process::id()));
    std::fs::create_dir_all(&meta)?;
    let before = rss_kib();

    let mut reclaim_state = reclaim::State::default();
    let mut pressure_state = PressureState {
        hot: 3,
        ..PressureState::default()
    };
    let mut times = Vec::with_capacity(COUNT);
    for index in 0..WARMUP + COUNT {
        let time = Instant::now();
        let now = f64::from(u32::try_from(index)?).mul_add(20_000.0, 5_000_000.0);
        let plan = reclaim::plan(&reclaim::Input {
            providers: PROVIDERS,
            groups: &groups,
            machine,
            cpu_measured: true,
            config: &config,
            state: &reclaim_state,
            now,
        });
        let ladder = pressure::plan(&pressure::Input {
            candidates: Candidates {
                providers: PROVIDERS,
                groups: &groups,
                machine,
                class_rank: &rank,
                behind: &|_| 0,
                class_count: 3,
                config: machine_config,
            },
            pausable: None,
            idle: None,
            sample: &sample,
            state: &pressure_state,
            now,
        });
        write_reclaim(&meta, &plan.state)?;
        write_pressure(&meta, &ladder.state)?;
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
    let max = *times.last().ok_or("no samples")?;
    writeln!(
        std::io::stdout().lock(),
        "reclaim pass decisions + state files: p50 {:.0} us, p95 {:.0} us, max {max:.0} us over {COUNT}; rss {} KiB (+{} KiB)",
        pick(&times, 0.5)?,
        pick(&times, 0.95)?,
        rss_kib(),
        rss_kib().saturating_sub(before),
    )?;
    let _removed = std::fs::remove_dir_all(&meta).is_ok();
    Ok(())
}
