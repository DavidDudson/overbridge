//! Time building the diff pane's elements for one frame on a synthetic 96k-row diff:
//! `cargo run --release -p ob-gui-diff-gpui --example bench`. Painting needs a window and is measured by the shell's
//! bench; this is the part the pane owns. The bench fails when a frame's build is over the 16.7 ms budget.

use std::fmt::Write as _;
use std::io::Write as _;
use std::time::Instant;

use ob_diff::parse_diff;
use ob_gui_api::{Key, Modifiers, Pane as _, Size, Theme};
use ob_gui_diff_gpui::{DiffConfig, DiffPane};

const RUNS: usize = 50;
const FILES: usize = 400;
const HUNKS: usize = 20;
const VIEWPORT: u32 = 1200;
const FRAME_BUDGET_MS: f64 = 16.7;

fn synthetic() -> Result<String, std::fmt::Error> {
    let mut text = String::new();
    for file in 0..FILES {
        writeln!(
            text,
            "diff --git a/f{file}.rs b/f{file}.rs\n--- a/f{file}.rs\n+++ b/f{file}.rs"
        )?;
        for hunk in 0..HUNKS {
            let at = hunk.saturating_mul(40).saturating_add(1);
            writeln!(text, "@@ -{at},10 +{at},11 @@")?;
            for ctx in 0..3 {
                writeln!(text, " let context_{ctx} = call(argument_{ctx}, other);")?;
            }
            for line in 0..4 {
                writeln!(
                    text,
                    "-    let value_{line} = compute(first_{line}, second);"
                )?;
            }
            for line in 0..5 {
                writeln!(
                    text,
                    "+    let value_{line} = compute(first_{line}, third_{line});"
                )?;
            }
            for ctx in 0..3 {
                writeln!(text, " let tail_{ctx} = finish(value_{ctx});")?;
            }
        }
    }
    Ok(text)
}

fn p50(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    times.get(times.len() / 2).copied().unwrap_or(f64::NAN)
}

fn press(pane: &mut DiffPane, name: &str) {
    pane.key(&Key {
        name: name.to_owned(),
        modifiers: Modifiers::NONE,
    });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let files = parse_diff(&synthetic()?)?;
    let mut pane = DiffPane::new(files, Theme::darcula(), DiffConfig::default());
    pane.resized(Size {
        width: 1600,
        height: VIEWPORT,
    });
    let rows = pane.state().layout().len();
    let mut cold = Vec::new();
    let mut warm = Vec::new();
    let mut scrolled = Vec::new();
    for run in 0..RUNS {
        // A different window each run, so the word-diff cache is cold for the first view of it.
        pane.scroll(i32::try_from(run.saturating_mul(997))?);
        let start = Instant::now();
        std::hint::black_box(pane.view());
        cold.push(start.elapsed().as_secs_f64() * 1000.0);
        let start = Instant::now();
        std::hint::black_box(pane.view());
        warm.push(start.elapsed().as_secs_f64() * 1000.0);
        let start = Instant::now();
        press(&mut pane, "j");
        std::hint::black_box(pane.view());
        scrolled.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let results = [
        ("view, window not seen before", p50(cold)),
        ("view, same window again", p50(warm)),
        ("one key and the view after it", p50(scrolled)),
    ];
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "{rows} rows, {VIEWPORT} px window, p50 of {RUNS} runs, ms"
    )?;
    let mut over = false;
    for (name, ms) in &results {
        writeln!(out, "{name:<34} {ms:>8.3}")?;
        over |= *ms > FRAME_BUDGET_MS;
    }
    if over {
        return Err("a frame is over the budget".into());
    }
    Ok(())
}
