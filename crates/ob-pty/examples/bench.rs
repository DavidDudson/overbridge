//! Idle cost of hosted sessions: starts N `cat` sessions and prints the host's RSS and CPU per session.
//! Run: `cargo run --release -p ob-pty --example bench -- 20`

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::io::{self, Write as _};
use std::thread;
use std::time::{Duration, Instant};

use ob_pty::{Host, Modes, NativePty, Size, Spawn};

/// Wait out `span` on the wall clock: a benchmark idles on purpose.
fn idle(span: Duration) {
    let Some(end) = Instant::now().checked_add(span) else {
        return;
    };
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        thread::park_timeout(left);
    }
}

fn status_kb(field: &str) -> u64 {
    fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|line| {
            line.strip_prefix(field)?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
        .unwrap_or(0)
}

fn cpu_ticks() -> u64 {
    let stat = fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let rest = stat.rsplit_once(')').map_or("", |(_, tail)| tail);
    let fields: Vec<u64> = rest
        .split_whitespace()
        .skip(11)
        .take(2)
        .filter_map(|field| field.parse().ok())
        .collect();

    fields.iter().sum()
}

fn main() -> Result<(), Box<dyn Error>> {
    let count: u64 = std::env::args()
        .nth(1)
        .and_then(|arg| arg.parse().ok())
        .unwrap_or(10);
    let base = status_kb("VmRSS:");
    let host = Host::new(Box::new(NativePty), 256 * 1024);
    let spec = Spawn {
        argv: vec!["cat".into()],
        env: BTreeMap::new(),
        cwd: "/".into(),
    };
    for step in 0..count {
        host.spawn(&format!("s{step}"), &spec, Size::default())?;
    }
    idle(Duration::from_secs(1));
    let (rss0, cpu0) = (status_kb("VmRSS:"), cpu_ticks());
    idle(Duration::from_secs(10));
    let cpu1 = cpu_ticks();
    let mut out = io::stdout().lock();
    writeln!(
        out,
        "sessions={count} host_rss_kb_base={base} host_rss_kb={rss0} rss_kb_per_session={}",
        rss0.saturating_sub(base).checked_div(count).unwrap_or(0)
    )?;
    writeln!(
        out,
        "idle_cpu_ticks_per_10s={} (100 ticks = 1 cpu-second)",
        cpu1.saturating_sub(cpu0)
    )?;

    writeln!(out, "mode_tracker_mb_per_s={}", tracker_throughput())?;

    Ok(())
}

/// Megabytes a second the mode tracker reads from busy TUI output (colour changes and cursor moves, with mode switches).
fn tracker_throughput() -> u64 {
    let line = b"\x1b[38;2;10;20;30mhello world\x1b[0m \x1b[12;40H plain text between the sequences \x1b[?2004h\x1b[?2004l\r\n";
    let chunk: Vec<u8> = line.iter().copied().cycle().take(16 * 1024).collect();
    let mut modes = Modes::default();
    let start = Instant::now();
    let rounds = 4096_u64;
    let megabytes = 64_u64; // rounds * 16 KiB
    for _ in 0..rounds {
        modes.feed(&chunk);
    }
    let micros = u64::try_from(start.elapsed().as_micros())
        .unwrap_or(u64::MAX)
        .max(1);

    megabytes
        .saturating_mul(1_000_000)
        .checked_div(micros)
        .unwrap_or(0)
}
