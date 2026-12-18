//! Snapshot cost against the git CLI. Run from the repo root:
//! `cargo run --release -p ob-turn --example snapshot -- <worktree> [runs]`, and
//! `bun crates/ob-turn/examples/bench.ts <worktree> [runs]` for the TypeScript original.
//! Prints p50 and p95 of: the git CLI sequence (read-tree HEAD, add -A, write-tree), this crate seeded from HEAD (same
//! commands, no node start-up) and this crate seeded from a copy of the worktree's index.

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

use ob_turn::snapshot::{Options, Seed, worktree_tree};

fn cli(dir: &Path) -> Option<String> {
    let tmp = tempfile::tempdir().ok()?;
    let index = tmp.path().join("index");
    let run = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_INDEX_FILE", &index)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|opts| opts.status.success())
    };

    run(&["read-tree", "HEAD"]);
    run(&["add", "-A", "--", "."])?;

    run(&["write-tree"]).map(|opts| String::from_utf8_lossy(&opts.stdout).trim().to_owned())
}

/// p50, p95 and the last tree of `runs` runs; `None` when there were none.
fn time(
    runs: usize,
    mut file: impl FnMut() -> Option<String>,
) -> Option<(f64, f64, Option<String>)> {
    let mut last = None;
    let mut ms: Vec<f64> = (0..runs)
        .map(|_| {
            let start = Instant::now();
            last = file();

            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();

    ms.sort_by(f64::total_cmp);

    Some((
        *ms.get(runs.div_euclid(2))?,
        *ms.get(runs.saturating_mul(95).div_euclid(100))?,
        last,
    ))
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or("usage: snapshot <worktree> [runs]")?;
    let runs: usize = args
        .next()
        .map_or(Ok(30), |rule| rule.parse())
        .map_err(|err| format!("runs: {err}"))?;
    let dir = Path::new(&dir);
    let head = Options {
        seed: Seed::Head,
        ..Options::default()
    };
    let index = Options {
        seed: Seed::Index,
        ..Options::default()
    };
    let sample = |name| format!("no runs: {name}");
    let rows = [
        (
            "git cli",
            time(runs, || cli(dir)).ok_or_else(|| sample("git cli"))?,
        ),
        (
            "rust head",
            time(runs, || worktree_tree(dir, &head)).ok_or_else(|| sample("rust head"))?,
        ),
        (
            "rust index",
            time(runs, || worktree_tree(dir, &index)).ok_or_else(|| sample("rust index"))?,
        ),
    ];
    let mut out = std::io::stdout().lock();

    for (name, (p50, p95, tree)) in &rows {
        writeln!(
            out,
            "{name:<11} p50_ms={p50:8.1} p95_ms={p95:8.1} tree={}",
            tree.as_deref().unwrap_or("none")
        )
        .map_err(|err| err.to_string())?;
    }

    let [
        (_, (base, _, cli_tree)),
        (_, (head_ms, _, head_tree)),
        (_, (index_ms, _, index_tree)),
    ] = rows;

    writeln!(
        out,
        "rust head / cli = {:.2}, rust index / cli = {:.2} (acceptance: at most 2.00)",
        head_ms / base,
        index_ms / base
    )
    .map_err(|err| err.to_string())?;

    if cli_tree != head_tree || head_tree != index_tree {
        return Err("the three paths must write the same tree".to_owned());
    }

    Ok(())
}
