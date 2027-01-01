//! `cargo run --release -p ob-gui-diff-gpui --example bench` on a synthetic 96k-row diff: times one frame's element build (painting is the shell bench's) and fails over the 16.7 ms budget.

use std::fmt::Write as _;
use std::io::Write as _;
use std::rc::Rc;
use std::time::Instant;

use ob_diff::parse_diff;
use ob_gui_api::{Key, Modifiers, Pane as _, Size, Theme};
use ob_gui_diff::FileFocus;
use ob_gui_diff_gpui::{DiffConfig, DiffPane, OnPick};
use ob_proto::gui::{FileNote, HunkNote};
use ob_syntax::Highlights;

const RUNS: usize = 50;
const FILES: usize = 400;
const HUNKS: usize = 20;
const VIEWPORT: u32 = 1200;
const FRAME_BUDGET_MS: f64 = 16.7;
/// Just under `ob_diff::MAX_WHOLE_BYTES` of the lines below, the largest text parsed whole.
const TEXT_LINES: usize = 1060;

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

/// One changed line in a Rust file whose whole text is sent, so the first view asks for all of it to be parsed.
fn whole_file(pane: &mut DiffPane) -> Result<f64, Box<dyn std::error::Error>> {
    let text: Vec<String> = (0..TEXT_LINES)
        .map(|no| format!("let value_{no} = compute(first_{no}, \"text\"); // note"))
        .collect();
    let kept = text.get(1).ok_or("no text")?;
    let diff = format!(
        "diff --git a/w.rs b/w.rs\n--- a/w.rs\n+++ b/w.rs\n@@ -2,2 +2,2 @@\n {kept}\n-old\n+{}\n",
        text.get(2).ok_or("no text")?
    );
    let files = parse_diff(&diff)?;
    let note = FileNote {
        path: "w.rs".to_owned(),
        hidden: false,
        reason: None,
        same_as: None,
        hunks: vec![HunkNote {
            blocks: Vec::new(),
            item: None,
        }],
        items: Vec::new(),
        source: None,
        text,
    };
    let focus = FileFocus {
        note,
        context: 3,
        relaxed_context: 3,
    };
    let times = (0..RUNS)
        .map(|_| {
            // An unchanged text keeps its parse, so each run drops it first.
            pane.set_files(Vec::new(), Vec::new());
            pane.set_files(files.clone(), vec![Some(focus.clone())]);
            let start = Instant::now();
            std::hint::black_box(pane.view());
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    Ok(p50(times))
}

/// The lines of a file whose function fold sent it whole, far over the size coloured whole.
const BIG_LINES: usize = 20_000;
const MANY_FILES: usize = 3000;

/// Frames of a warm window over a big file that has its text.
fn big_file(pane: &mut DiffPane) -> Result<f64, Box<dyn std::error::Error>> {
    let text: Vec<String> = (0..BIG_LINES)
        .map(|no| format!("let value_{no} = compute(first_{no}, \"text\"); // note"))
        .collect();
    let mut diff =
        "diff --git a/w.rs b/w.rs\n--- a/w.rs\n+++ b/w.rs\n@@ -1,200 +1,200 @@\n".to_owned();
    for line in text.iter().take(200) {
        writeln!(diff, " {line}")?;
    }
    let note = FileNote {
        path: "w.rs".to_owned(),
        hidden: false,
        reason: None,
        same_as: None,
        hunks: vec![HunkNote {
            blocks: Vec::new(),
            item: None,
        }],
        items: Vec::new(),
        source: None,
        text,
    };
    let focus = FileFocus {
        note,
        context: 3,
        relaxed_context: 3,
    };
    pane.set_files(parse_diff(&diff)?, vec![Some(focus)]);
    pane.toggle_everything();
    Ok(repeated(|| {
        std::hint::black_box(pane.view());
    }))
}

/// A frame of the pane and its file column over a diff of many files.
fn many_files(pane: &mut DiffPane) -> Result<f64, Box<dyn std::error::Error>> {
    let mut diff = String::new();
    for file in 0..MANY_FILES {
        writeln!(
            diff,
            "diff --git a/dir/f{file}.rs b/dir/f{file}.rs\n--- a/dir/f{file}.rs\n+++ b/dir/f{file}.rs\n@@ -1 +1 @@\n-a\n+b"
        )?;
    }
    pane.set_files(parse_diff(&diff)?, Vec::new());
    let on_pick: OnPick = Rc::new(|_, _, _| {});
    Ok(repeated(|| {
        std::hint::black_box(pane.view());
        std::hint::black_box(pane.file_column(&on_pick));
    }))
}

fn repeated(mut work: impl FnMut()) -> f64 {
    p50((0..RUNS)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect())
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
    let mut pane = DiffPane::new(
        files,
        Theme::darcula(),
        DiffConfig {
            highlights: Highlights::new(&[ob_provider_rust_syntax::HIGHLIGHTS]),
            ..DiffConfig::default()
        },
    );
    pane.resized(Size {
        width: 1600,
        height: VIEWPORT,
    });
    let rows = pane.state().layout().len();
    let mut cold = Vec::new();
    let mut warm = Vec::new();
    let mut scrolled = Vec::new();
    for run in 0..RUNS {
        // A different window each run keeps the word-diff cache cold.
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
    // Split to unified to word diff.
    press(&mut pane, "m");
    press(&mut pane, "m");
    pane.scroll(i32::MIN);
    let mut words = Vec::new();
    for _ in 0..RUNS {
        // Past the last window each time, and RUNS of them fit inside the layout.
        pane.scroll(997);
        let start = Instant::now();
        std::hint::black_box(pane.view());
        words.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    // Back to split for the cases below.
    press(&mut pane, "m");
    let results = [
        ("word diff, window not seen before", p50(words)),
        ("view, window not seen before", p50(cold)),
        ("view, same window again", p50(warm)),
        ("one key and the view after it", p50(scrolled)),
        ("first view of a 64 KiB file", whole_file(&mut pane)?),
        ("view of a 20k-line file's text", big_file(&mut pane)?),
        ("view and column, 3000 files", many_files(&mut pane)?),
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
