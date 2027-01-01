//! Times this crate on a diff file, from the repo root: `cargo run --release -p ob-diff --example bench -- diff.txt`

use std::io::Write as _;
use std::time::Instant;

use ob_diff::{FocusOptions, Languages, analyze, parse_diff};

const LANGUAGES: Languages = Languages::new(&[
    ob_provider_rust::DIFF,
    ob_provider_typescript::DIFF,
    ob_provider_languages::DIFF,
]);

fn options() -> FocusOptions {
    FocusOptions {
        languages: LANGUAGES,
        ..FocusOptions::default()
    }
}

const RUNS: usize = 200;
const BUDGET_MS: f64 = 20.0;

fn main() -> Result<(), String> {
    let path = std::env::args().nth(1).ok_or("usage: bench <diff-file>")?;
    let text = std::fs::read_to_string(&path).map_err(|err| format!("{path}: {err}"))?;
    let options = options();
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            let files = parse_diff(&text).and_then(|data| analyze(&data, &options));
            std::hint::black_box(&files);

            files.map(|_| start.elapsed().as_secs_f64() * 1000.0)
        })
        .collect::<Result<_, _>>()
        .map_err(|entry: ob_diff::DiffError| entry.to_string())?;

    times.sort_by(f64::total_cmp);
    let at = |idx: usize| times.get(idx).copied().ok_or("no timings");
    let (p50, p95) = (at(RUNS / 2)?, at(RUNS * 95 / 100)?);

    writeln!(
        std::io::stdout(),
        "rust lines={} p50_ms={p50:.3} p95_ms={p95:.3} budget_ms={BUDGET_MS}",
        text.lines().count()
    )
    .map_err(|err| err.to_string())?;
    assert!(
        p50 < BUDGET_MS,
        "parse + analysis p50 {p50:.3} ms is over the {BUDGET_MS} ms budget"
    );

    Ok(())
}
