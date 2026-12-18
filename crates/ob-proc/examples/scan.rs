//! Timing for the PR: one `/proc` scan (real and a fake 300-process tree) and the pure planners over the golden
//! 300-process machine. `cargo run --release -p ob-proc --example scan`.

use std::collections::HashSet;
use std::error::Error;
use std::fs;
use std::io::{self, Write as _};
use std::time::{Duration, Instant};

use ob_proc::ProcFs;
use ob_proc::model::{PROC_ENV_NAMES, ProcInfo};
use ob_proc::tree::workspace_owners;
use ob_proc::usage::{UsageInput, usage_snapshot};

const RUNS: usize = 200;

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times.get(times.len() / 2).copied().unwrap_or_default()
}

fn time<Item>(mut file: impl FnMut() -> Item) -> Duration {
    median(
        (0..RUNS)
            .map(|_| {
                let start = Instant::now();
                std::hint::black_box(file());
                start.elapsed()
            })
            .collect(),
    )
}

fn fake_proc(num: u32) -> io::Result<tempfile::TempDir> {
    let dir = tempfile::TempDir::new()?;
    fs::write(dir.path().join("uptime"), "5000.50 100.00\n")?;
    for pid in 1..=num {
        let data = dir.path().join(pid.to_string());
        fs::create_dir_all(&data)?;
        let ppid = pid / 2;
        fs::write(
            data.join("stat"),
            format!("{pid} (bun) S {ppid} {pid} 0 0 0 0 0 0 0 0 150 50 0 0 20 0 1 0 1000 0 25 0\n"),
        )?;
        fs::write(
            data.join("cmdline"),
            "bun\0/x/src/cli.ts\0sidebar\0--ws\0a\0",
        )?;
        fs::write(
            data.join("environ"),
            "HOME=/h\0OVERBRIDGE_ROOT=/r\0OVERBRIDGE_NAME=a\0PATH=/bin\0",
        )?;
    }
    Ok(dir)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut out = io::stdout().lock();
    let ms = |data: Duration| data.as_secs_f64() * 1000.0;

    let fake = fake_proc(300)?;
    let fs300 = ProcFs::new(fake.path());
    let scan = time(|| fs300.list_proc_info(&PROC_ENV_NAMES, false));
    writeln!(
        out,
        "scan fake /proc, 300 procs: {:.3} ms (median of {RUNS})",
        ms(scan)
    )?;

    if let Some(real) = ProcFs::system() {
        let count = real
            .list_proc_info(&PROC_ENV_NAMES, false)
            .map_or(0, |pred| pred.len());
        let ticket = time(|| real.list_proc_info(&PROC_ENV_NAMES, false));
        writeln!(out, "scan real /proc, {count} procs: {:.3} ms", ms(ticket))?;
        let env = time(|| real.list_env_procs("OVERBRIDGE_NAME"));
        writeln!(
            out,
            "env scan real /proc (the priority pass's own): {:.3} ms",
            ms(env)
        )?;
        let groups = time(|| real.list_procs());
        writeln!(out, "stat-only scan real /proc: {:.3} ms", ms(groups))?;
    }

    let golden: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/golden.json"))?;
    let case = golden
        .get("usage")
        .and_then(serde_json::Value::as_array)
        .and_then(|cases| {
            cases
                .iter()
                .find(|case| case.get("name") == Some(&"big-300".into()))
        })
        .ok_or("big-300 case missing")?;
    let procs: Vec<ProcInfo> = serde_json::from_value(
        case.get("input")
            .and_then(|input| input.get("procs"))
            .ok_or("big-300 has no procs")?
            .clone(),
    )?;
    let known: HashSet<String> = (0..24).map(|idx| format!("w{idx}")).collect();
    let none = |_: &str| Vec::new();
    let input = UsageInput {
        procs: &procs,
        root: "/r",
        server_pid: Some(1001),
        live_host: Some(1000),
        known: &known,
        subagents: &none,
        previous: None,
        now: 10_000.0,
    };
    writeln!(
        out,
        "workspace_owners, {} procs: {:.3} ms",
        procs.len(),
        ms(time(|| workspace_owners(&procs)))
    )?;
    writeln!(
        out,
        "usage_snapshot, {} procs: {:.3} ms",
        procs.len(),
        ms(time(|| usage_snapshot(&input)))
    )?;

    Ok(())
}
