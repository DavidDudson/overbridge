//! Idle cost of hosted sessions: starts N `cat` sessions and prints the host's RSS and CPU per session.
//! Run: `cargo run --release -p ob-pty --example bench -- 20`

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::io::{self, Write as _};
use std::thread;
use std::time::{Duration, Instant};

use ob_pty::{Host, NativePty, Size, Spawn};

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

    Ok(())
}
