//! `cargo run --release -p obd --example diff_bench`: times `GET /view/diff/<ws>` on synthetic repos.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use http_body_util::BodyExt as _;
use obd::diff_run::{DiffHandle, answer};

const RUNS: usize = 5;
/// (name, files, functions per file, every nth function changed)
const SHAPES: [(&str, usize, usize, usize); 4] = [
    ("10 files of 200 lines", 10, 40, 4),
    ("100 files of 500 lines", 100, 100, 10),
    ("1000 files of 50 lines", 1000, 10, 5),
    ("2 files of 20k lines", 2, 4000, 40),
];

fn source(
    file: usize,
    functions: usize,
    changed: Option<usize>,
) -> Result<String, std::fmt::Error> {
    let mut text = String::new();
    for at in 0..functions {
        let value = match changed {
            Some(nth) if at.is_multiple_of(nth) => "changed",
            _ => "first",
        };
        writeln!(text, "pub fn item_{file}_{at}(input: u32) -> u32 {{")?;
        writeln!(text, "    let {value} = input.saturating_add({at});")?;
        writeln!(text, "    // keep the value")?;
        writeln!(text, "    {value}\n}}")?;
    }
    Ok(text)
}

fn git(dir: &Path, args: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let done = Command::new("git")
        .args([
            "-c",
            "user.name=bench",
            "-c",
            "user.email=bench@example.invalid",
        ])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(dir)
        .output()?;
    if done.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&done.stderr).into_owned().into())
}

fn repo(
    root: &Path,
    files: usize,
    functions: usize,
    nth: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = root.join("ws").join("repo");
    std::fs::create_dir_all(&dir)?;
    git(&dir, &["init", "-q", "-b", "main"])?;
    for file in 0..files {
        std::fs::write(
            dir.join(format!("f{file}.rs")),
            source(file, functions, None)?,
        )?;
    }
    git(&dir, &["add", "."])?;
    git(&dir, &["commit", "-q", "-m", "base"])?;
    for file in 0..files {
        std::fs::write(
            dir.join(format!("f{file}.rs")),
            source(file, functions, Some(nth))?,
        )?;
    }
    Ok(())
}

fn p50(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    times.get(times.len() / 2).copied().unwrap_or(f64::NAN)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut out = std::io::stdout().lock();
    writeln!(out, "GET /view/diff, uncommitted, p50 of {RUNS} runs")?;
    for (name, files, functions, nth) in SHAPES {
        let root =
            std::env::temp_dir().join(format!("ob-diff-bench-{}-{files}", std::process::id()));
        repo(&root, files, functions, nth)?;
        let read = |handle: &DiffHandle| -> Result<(f64, usize), String> {
            let start = Instant::now();
            let body = runtime.block_on(async {
                let reply = answer(handle, "ws", Some("scope=uncommitted"), false).await;
                reply
                    .into_body()
                    .collect()
                    .await
                    .map(http_body_util::Collected::to_bytes)
            });
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            Ok((ms, body.map_err(|error| error.to_string())?.len()))
        };
        let mut first = Vec::new();
        let mut again = Vec::new();
        let mut bytes = 0;
        for _ in 0..RUNS {
            let handle = DiffHandle::new(root.clone());
            first.push(read(&handle)?.0);
            let (ms, size) = read(&handle)?;
            again.push(ms);
            bytes = size;
        }
        writeln!(
            out,
            "{name:<26} first {:>8.1} ms, again {:>8.1} ms {:>7} KiB",
            p50(first),
            p50(again),
            bytes / 1024
        )?;
        std::fs::remove_dir_all(&root)?;
    }
    Ok(())
}
