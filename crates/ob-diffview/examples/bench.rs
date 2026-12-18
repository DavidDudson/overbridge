//! Time the diff view model on a synthetic 96k-row diff:
//! `cargo run --release -p ob-diffview --example bench`. The budget is the frame the pane scrolls in (16.7 ms p50,
//! #590 spike); the numbers here are what the model adds before a row is drawn.

use std::fmt::Write as _;
use std::io::Write as _;
use std::time::Instant;

use ob_diff::{FileDiff, parse_diff};
use ob_diffview::{Folds, HunkId, Layout, Mode, Row, SpanCache, line_of};

const RUNS: usize = 50;
const FILES: usize = 400;
const HUNKS: usize = 20;
const VIEWPORT: usize = 60;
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
            writeln!(text, "@@ -{at},12 +{at},13 @@")?;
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

fn timed<T>(mut work: impl FnMut() -> T) -> f64 {
    p50((0..RUNS)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(work());
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect())
}

/// What a frame does with the model: resolve the rows in view and take the spans of each pair.
fn draw(layout: &Layout, files: &[FileDiff], start: usize, cache: &mut SpanCache) -> usize {
    layout
        .window(start, VIEWPORT)
        .iter()
        .filter_map(|row| {
            let Row::Pair {
                id,
                removed: Some(old),
                added: Some(new),
            } = *row
            else {
                return None;
            };
            let (old, new) = (line_of(files, id, old)?, line_of(files, id, new)?);
            Some(cache.pair(*row, &old.text, &new.text).0.len())
        })
        .sum()
}

fn main() -> Result<(), String> {
    let text = synthetic().map_err(|err| err.to_string())?;
    let files = parse_diff(&text).map_err(|err| err.to_string())?;
    let none = Folds::new();
    let layout = Layout::build(&files, Mode::Split, &none);
    let folds: Folds = (0..FILES).map(|file| HunkId { file, hunk: 0 }).collect();
    let middle = layout.len() / 2;
    let mut cache = SpanCache::new(4096);

    let pairs = layout
        .window(middle, VIEWPORT)
        .iter()
        .filter(|row| {
            matches!(
                row,
                Row::Pair {
                    removed: Some(_),
                    added: Some(_),
                    ..
                }
            )
        })
        .count();
    let parse_ms = timed(|| parse_diff(&text));
    let split_ms = timed(|| Layout::build(&files, Mode::Split, &none));
    let inline_ms = timed(|| Layout::build(&files, Mode::Inline, &none));
    let fold_ms = timed(|| Layout::build(&files, Mode::Split, &folds));
    // A viewport of never-seen rows: one cold cache per run, so every pair pays its word diff.
    let frame_ms = timed(|| {
        let mut cold = SpanCache::new(4096);
        draw(&layout, &files, middle, &mut cold)
    });
    let warm_ms = timed(|| draw(&layout, &files, middle, &mut cache));

    writeln!(
        std::io::stdout(),
        "rows={} parse_ms={parse_ms:.2} split_ms={split_ms:.2} inline_ms={inline_ms:.2} fold_ms={fold_ms:.2} \
         pairs={pairs} cold_frame_ms={frame_ms:.3} warm_frame_ms={warm_ms:.3}",
        layout.len()
    )
    .map_err(|err| err.to_string())?;
    for (name, ms) in [
        ("split", split_ms),
        ("inline", inline_ms),
        ("fold", fold_ms),
        ("cold frame", frame_ms),
    ] {
        assert!(
            ms < FRAME_BUDGET_MS,
            "{name} p50 {ms:.2} ms is over the {FRAME_BUDGET_MS} ms frame budget"
        );
    }
    Ok(())
}
