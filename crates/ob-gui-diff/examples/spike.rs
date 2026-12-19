//! Time the native diff pane on a real diff file: `cargo run --release -p ob-gui-diff --example spike -- <file.diff>`.
//! Prints parse, first-paint (state build plus the first window of rows) and scroll times, p50 and p99 over 200 runs.

use std::io::Write as _;
use std::time::Instant;

use ob_diff::parse_diff;
use ob_diffview::Mode;
use ob_gui_diff::{DiffState, Move};

const RUNS: usize = 200;
const VIEWPORT: usize = 60;

/// `per_mille` of 500 is the median, 990 is p99.
fn percentile(times: &mut [f64], per_mille: usize) -> f64 {
    times.sort_by(f64::total_cmp);
    let index = times
        .len()
        .saturating_sub(1)
        .saturating_mul(per_mille)
        .saturating_add(500)
        / 1000;
    times.get(index).copied().unwrap_or(f64::NAN)
}

fn timed<Output>(mut work: impl FnMut() -> Output) -> Vec<f64> {
    (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(work());
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect()
}

fn report(out: &mut impl std::io::Write, name: &str, mut times: Vec<f64>) -> std::io::Result<()> {
    let p50 = percentile(&mut times, 500);
    let p99 = percentile(&mut times, 990);
    writeln!(out, "{name:<40} p50 {p50:>8.3} ms  p99 {p99:>8.3} ms")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: spike <file.diff>")?;
    let text = std::fs::read_to_string(path)?;
    let files = parse_diff(&text)?;
    let mut out = std::io::stdout().lock();
    report(&mut out, "parse diff text", timed(|| parse_diff(&text)))?;
    for mode in [Mode::Split, Mode::Inline] {
        let label = if mode == Mode::Split {
            "split"
        } else {
            "inline"
        };
        report(
            &mut out,
            &format!("first paint {label} (state + window)"),
            timed(|| {
                let state = DiffState::new(files.clone(), mode);
                state.visible(VIEWPORT).len()
            }),
        )?;
        let mut state = DiffState::new(files.clone(), mode);
        let total = state.layout().len();
        writeln!(out, "{label}: {total} rows")?;
        report(
            &mut out,
            &format!("scroll {label}: 3 rows and the window"),
            timed(|| {
                state.scroll(Move::Down(3), VIEWPORT);
                if state.top().saturating_add(VIEWPORT) >= total {
                    state.scroll(Move::Up(total), VIEWPORT);
                }
                state.visible(VIEWPORT).len()
            }),
        )?;
    }
    Ok(())
}
