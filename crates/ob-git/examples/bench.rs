//! Times every read on the CLI and on gix against real repos: `cargo run --release -p ob-git --example bench -- <repo>...`.
//! Prints a markdown table (p50 in microseconds, runs per cell in the header) for `docs/architecture.md`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use ob_git::{CliGit, GitRead as _, GixGit};

const RUNS: usize = 25;

fn p50(mut samples: Vec<u128>) -> u128 {
    samples.sort_unstable();

    samples.get(samples.len() / 2).copied().unwrap_or(0)
}

fn time<T>(mut func: impl FnMut() -> T) -> u128 {
    let samples = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(func());

            start.elapsed().as_micros()
        })
        .collect();

    p50(samples)
}

#[expect(clippy::print_stdout, reason = "the benchmark's report is its output")]
fn report(repo: &Path) {
    let cli = CliGit::default();
    let gix = GixGit;
    println!(
        "\n### {} (p50 over {RUNS} runs, microseconds)\n",
        repo.display()
    );
    println!("| operation | cli | gix | gix/cli |");
    println!("| --- | ---: | ---: | ---: |");

    let row = |op: &str, cli_ns: u128, gix_ns: Option<u128>| match gix_ns {
        Some(gix_ns) => println!(
            "| {op} | {cli_ns} | {gix_ns} | {:.2} |",
            ob_fs::f64_from_u64(u64::try_from(gix_ns).unwrap_or(u64::MAX))
                / ob_fs::f64_from_u64(u64::try_from(cli_ns.max(1)).unwrap_or(u64::MAX))
        ),
        None => println!("| {op} | {cli_ns} | n/a | n/a |"),
    };

    row(
        "current_branch",
        time(|| cli.current_branch(repo)),
        Some(time(|| gix.current_branch(repo))),
    );
    row(
        "head_sha",
        time(|| cli.head_sha(repo)),
        Some(time(|| gix.head_sha(repo))),
    );
    row(
        "head_time_ms",
        time(|| cli.head_time_ms(repo)),
        Some(time(|| gix.head_time_ms(repo))),
    );
    row(
        "has_unpushed",
        time(|| cli.has_unpushed(repo)),
        Some(time(|| gix.has_unpushed(repo))),
    );
    row(
        "commits_past HEAD~1",
        time(|| cli.commits_past(repo, "HEAD~1")),
        Some(time(|| gix.commits_past(repo, "HEAD~1"))),
    );
    row(
        "merge_base HEAD HEAD~1",
        time(|| cli.merge_base(repo, "HEAD", "HEAD~1")),
        Some(time(|| gix.merge_base(repo, "HEAD", "HEAD~1"))),
    );
    row(
        "contained_in_pr_head HEAD",
        time(|| cli.contained_in_pr_head(repo, "HEAD")),
        Some(time(|| gix.contained_in_pr_head(repo, "HEAD"))),
    );
    row(
        "has_stash",
        time(|| cli.has_stash(repo, &[])),
        Some(time(|| gix.has_stash(repo, &["main"]))),
    );
    row("is_dirty", time(|| cli.is_dirty(repo)), None);
    row("changed_files", time(|| cli.changed_files(repo, 50)), None);
}

fn main() {
    for arg in std::env::args().skip(1) {
        report(&PathBuf::from(arg));
    }
}
