//! Queue wait overhead for a start on an empty queue: write the ticket, pass the gate, start. 200 runs, p50 and p95 in ms; the target is under 5 ms.
//! `cargo run --release -p ob-check --example queue_bench`.

use std::error::Error;
use std::io::Write as _;
use std::time::Instant;

use ob_check::queue::{
    Clock as _, Env, SystemClock, SystemHost, WaitConfig, leave, wait_for_start, write_ticket,
};
use ob_checkq::gate;
use ob_checkq::ticket::{Ticket, file_name};

const RUNS: usize = 200;
const ACCEPTANCE_MS: f64 = 5.0;

/// Nearest-rank sample at fraction `num`/`den` of the sorted runs.
fn quantile(sorted: &[f64], num: usize, den: usize) -> f64 {
    let last = sorted.len().saturating_sub(1);
    let at = last
        .saturating_mul(num)
        .saturating_add(den.div_euclid(2))
        .checked_div(den)
        .unwrap_or(0);

    sorted.get(at).copied().unwrap_or_default()
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let queue = dir.path().join("check-queue");
    std::fs::create_dir_all(&queue)?;

    // unreachable limits: measure the gate's own cost, not this host's load
    let settings = gate::Settings {
        max_load_percent: 1.0e9,
        max_cpu_percent: 100.0,
        max_parallel: None,
        heavy_max_parallel: 1,
        skip_queue_seconds: 0,
        load_settle_ms: 60_000,
        skip_min_runs: 3,
        heavy_skip_queue_seconds: 0,
        heavy_memory_floor_bytes: 0,
    };
    let clock = SystemClock;
    let host = SystemHost;
    let env = Env {
        clock: &clock,
        host: &host,
    };
    let mut samples = Vec::with_capacity(RUNS);

    for _ in 0..RUNS {
        let started = Instant::now();
        let ticket = Ticket {
            pid: i64::from(std::process::id()),
            ws: "bench".into(),
            repo: "app".into(),
            command: "true".into(),
            queued_at_ms: clock.now_ms(),
            priority: None,
            rank: None,
            icon: None,
            heavy: None,
            peak_bytes: None,
            run_pid: None,
            running_since_ms: None,
            hold: None,
            lane: None,
            requeued_at_ms: None,
            armada: None,
            behind: None,
            kind: None,
        };
        let cfg = WaitConfig {
            dir: &queue,
            settings: &settings,
            wait_seconds: 60,
            deadline_ms: clock.now_ms().saturating_add(60_000),
            redact: str::to_owned,
        };

        write_ticket(&queue.join(file_name(&ticket)), &ticket)?;
        let outcome = wait_for_start(&ticket, &cfg, &env, &mut |_| {}, &mut |_, _| {});
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
        leave(&queue, &ticket);
        assert!(outcome.started, "an empty queue must start at once");
    }

    samples.sort_by(f64::total_cmp);
    let (p50, p95) = (quantile(&samples, 1, 2), quantile(&samples, 19, 20));
    let verdict = if p95 < ACCEPTANCE_MS { "ok" } else { "over" };

    writeln!(
        std::io::stdout().lock(),
        "empty-queue start, {RUNS} runs: p50 {p50:.3} ms, p95 {p95:.3} ms ({verdict}, limit {ACCEPTANCE_MS} ms)"
    )?;

    if verdict == "ok" {
        Ok(())
    } else {
        Err(format!("queue wait p95 {p95:.3} ms is over {ACCEPTANCE_MS} ms").into())
    }
}
