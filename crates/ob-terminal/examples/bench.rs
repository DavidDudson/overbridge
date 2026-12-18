//! Time the terminal model on a busy screen: `cargo run --release -p ob-terminal --example bench`.
//! The budget is the 16.7 ms frame the GUI panes draw in (#590 spike); these numbers are what the model adds before
//! a glyph is drawn. It exits 1 when a snapshot is over the frame.

use std::fmt::Write as _;
use std::io::Write as _;
use std::process::ExitCode;
use std::time::Instant;

use ob_terminal::{Screen, ScreenConfig};

const COLUMNS: usize = 200;
const ROWS: usize = 50;
const RUNS: usize = 50;
const FEED_LINES: usize = 50_000;
const SCROLLBACK_LINES: usize = 10_000;
const FRAME_BUDGET_MS: f64 = 16.7;
const PAGE_BYTES: usize = 4096;
const MIB: f64 = 1_048_576.0;

/// A line of `COLUMNS` characters with a colour change every ten, like syntax highlighted output.
fn coloured_line(seed: usize) -> std::io::Result<String> {
    let mut line = String::new();
    for chunk in 0..COLUMNS / 10 {
        let colour = 31_usize.saturating_add(seed.saturating_add(chunk) % 7);
        write!(line, "\x1b[{colour}m0123456789").map_err(std::io::Error::other)?;
    }
    line.push_str("\x1b[0m\r\n");
    Ok(line)
}

fn resident_mib() -> Option<f64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: usize = statm.split_whitespace().nth(1)?.parse().ok()?;
    let bytes = u32::try_from(pages.saturating_mul(PAGE_BYTES)).ok()?;
    Some(f64::from(bytes) / MIB)
}

fn p50(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    times.get(times.len() / 2).copied().unwrap_or(f64::NAN)
}

fn main() -> std::io::Result<ExitCode> {
    let mut out = std::io::stdout();
    let lines: Vec<String> = (0..FEED_LINES)
        .map(coloured_line)
        .collect::<Result<_, _>>()?;
    let bytes: usize = lines.iter().map(String::len).sum();

    let before = resident_mib();
    let start = Instant::now();
    let mut screen = Screen::new(
        COLUMNS,
        ROWS,
        ScreenConfig {
            scrollback_lines: SCROLLBACK_LINES,
        },
    );
    let create_ms = start.elapsed().as_secs_f64() * 1000.0;
    let blank = resident_mib();

    let start = Instant::now();
    for line in &lines {
        screen.feed(line.as_bytes());
    }
    let feed_secs = start.elapsed().as_secs_f64();
    let full = resident_mib();

    let snapshot_ms = p50((0..RUNS)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(screen.snapshot());
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect());

    let mib_fed = f64::from(u32::try_from(bytes).unwrap_or(u32::MAX)) / MIB;
    let rss =
        |value: Option<f64>| value.map_or_else(|| "n/a".to_owned(), |mib| format!("{mib:.1} MiB"));
    writeln!(
        out,
        "{COLUMNS}x{ROWS} screen, {SCROLLBACK_LINES} scrollback lines, {FEED_LINES} coloured lines fed"
    )?;
    writeln!(out, "create:        {create_ms:.3} ms")?;
    writeln!(
        out,
        "feed:          {:.1} MiB/s ({mib_fed:.1} MiB in {feed_secs:.3} s)",
        mib_fed / feed_secs
    )?;
    writeln!(
        out,
        "snapshot p50:  {snapshot_ms:.3} ms (frame {FRAME_BUDGET_MS} ms)"
    )?;
    writeln!(
        out,
        "rss:           {} before, {} blank, {} with full scrollback",
        rss(before),
        rss(blank),
        rss(full)
    )?;
    Ok(if snapshot_ms > FRAME_BUDGET_MS {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}
