//! `cargo run --release -p ob-gui-diff --example bench` on a synthetic 96k-row diff. Fails when an operation does not fit the 16.7 ms frame.

use std::fmt::Write as _;
use std::io::Write as _;
use std::time::Instant;

use ob_diff::parse_diff;
use ob_diffview::Mode;
use ob_gui_diff::{DiffState, Move, Side};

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

fn timed<Output>(mut work: impl FnMut() -> Output) -> f64 {
    p50((0..RUNS)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(work());
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let text = synthetic()?;
    let files = parse_diff(&text)?;
    let mut rows = Vec::new();
    let mut state = DiffState::new(files.clone(), Mode::Split);
    let total = state.layout().len();
    let build = timed(|| DiffState::new(files.clone(), Mode::Split));
    let cursor_in_the_middle =
        |diff: &mut DiffState| diff.move_cursor(Move::Down(total / 2), VIEWPORT);
    cursor_in_the_middle(&mut state);
    for index in 0..50 {
        state.move_cursor(Move::Down(7), VIEWPORT);
        if let Some(mut draft) = state.draft_comment(Side::New) {
            draft.body = format!("comment {index}");
            state.save_comment(draft);
        }
    }
    rows.push(("build state (clone of files + split layout)", build));
    rows.push((
        "next hunk (incl. one state clone)",
        timed(|| state.clone().next_hunk(VIEWPORT)),
    ));
    let mut toggled = state.clone();
    rows.push((
        "toggle mode (layout + anchor)",
        timed(|| {
            let mode = if toggled.mode() == Mode::Split {
                Mode::Inline
            } else {
                Mode::Split
            };
            toggled.set_mode(mode, VIEWPORT);
        }),
    ));
    let mut folded = state.clone();
    rows.push(("toggle fold", timed(|| folded.toggle_fold(VIEWPORT))));
    rows.push(("minimap 200 buckets", timed(|| state.minimap(200))));
    rows.push((
        "gutter marks of a viewport",
        timed(|| state.gutter_marks(VIEWPORT)),
    ));
    rows.push((
        "comment rows (50 comments)",
        timed(|| state.comment_rows().len()),
    ));
    let mut selecting = state.clone();
    selecting.toggle_selection();
    selecting.move_cursor(Move::Down(VIEWPORT), VIEWPORT);
    rows.push((
        "copy a 60-row selection",
        timed(|| selecting.selected_text()),
    ));
    let mut out = std::io::stdout().lock();
    writeln!(out, "{total} rows, p50 of {RUNS} runs, ms")?;
    let mut over = false;
    for (name, ms) in &rows {
        writeln!(out, "{name:<46} {ms:>8.3}")?;
        over |= *ms > FRAME_BUDGET_MS;
    }
    if over {
        return Err("an operation is over the frame budget".into());
    }
    Ok(())
}
