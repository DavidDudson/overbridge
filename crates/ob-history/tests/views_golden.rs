//! `ob-history` against what the TypeScript `overbridge history` printed over the perf fixture set
//! (regenerate with `TZ=UTC bun tools/history-views-golden.ts`): byte-equal text and JSON, one case per view.

use std::fs;
use std::path::PathBuf;

use assert_cmd::Command;
use pretty_assertions::assert_eq;
use rstest::rstest;

const NOW: &str = "1760000000000";

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
}

fn run(set: &str, args: &[&str]) -> anyhow::Result<std::process::Output> {
    let golden = golden_dir();
    Ok(Command::cargo_bin("ob-history")?
        .arg("--meta")
        .arg(golden.join(set).join("meta"))
        .arg("--deps")
        .arg(golden.join("perf").join("deps.json"))
        .args(["--now-ms", NOW])
        .args(args)
        .output()?)
}

/// Golden file and arguments, per fixture set: `perf` is the shared perf fixture, `edge` the hand-built one.
const CASES: &[(&str, &str, &[&str])] = &[
    ("perf", "summary.txt", &[]),
    ("perf", "summary.json", &["--json"]),
    ("perf", "summary-alpha.txt", &["--ws", "alpha"]),
    ("perf", "summary-24h.txt", &["--hours", "24"]),
    ("perf", "total.txt", &["--by", "total"]),
    ("perf", "total.json", &["--by", "total", "--json"]),
    ("perf", "commands.txt", &["--by", "commands"]),
    ("perf", "commands.json", &["--by", "commands", "--json"]),
    (
        "perf",
        "commands-slow.txt",
        &["--by", "commands", "--slower-than", "10s"],
    ),
    (
        "perf",
        "commands-failed.txt",
        &["--by", "commands", "--failed"],
    ),
    ("perf", "repo.txt", &["--by", "repo"]),
    ("perf", "repo.json", &["--by", "repo", "--json"]),
    ("perf", "repo-24h.txt", &["--by", "repo", "--hours", "24"]),
    ("perf", "calls.txt", &["--by", "calls"]),
    ("perf", "calls.json", &["--by", "calls", "--json"]),
    (
        "perf",
        "calls-alpha.txt",
        &["--by", "calls", "--ws", "alpha"],
    ),
    (
        "perf",
        "calls-bash.txt",
        &["--by", "calls", "--tool", "bash"],
    ),
    (
        "perf",
        "calls-repl.txt",
        &["--by", "calls", "--tool", "repl"],
    ),
    ("perf", "calls-failed.txt", &["--by", "calls", "--failed"]),
    (
        "perf",
        "calls-slow.txt",
        &["--by", "calls", "--slower-than", "5s"],
    ),
    ("perf", "calls-retried.txt", &["--by", "calls", "--retried"]),
    (
        "perf",
        "calls-large.txt",
        &["--by", "calls", "--larger-than", "10k"],
    ),
    ("perf", "calls-24h.txt", &["--by", "calls", "--hours", "24"]),
    ("perf", "patterns.txt", &["--by", "patterns"]),
    ("perf", "patterns.json", &["--by", "patterns", "--json"]),
    ("perf", "output.txt", &["--by", "output"]),
    ("perf", "output.json", &["--by", "output", "--json"]),
    ("perf", "retries.txt", &["--by", "retries"]),
    ("perf", "retries.json", &["--by", "retries", "--json"]),
    ("perf", "repl.txt", &["--by", "repl"]),
    ("perf", "repl.json", &["--by", "repl", "--json"]),
    ("perf", "chains.txt", &["--by", "chains"]),
    ("perf", "chains.json", &["--by", "chains", "--json"]),
    ("perf", "failures.txt", &["--by", "failures"]),
    ("perf", "failures.json", &["--by", "failures", "--json"]),
    ("perf", "scripts.txt", &["--by", "scripts"]),
    ("perf", "scripts.json", &["--by", "scripts", "--json"]),
    ("perf", "gates.txt", &["--by", "gates"]),
    ("perf", "gates.json", &["--by", "gates", "--json"]),
    (
        "perf",
        "patterns-24h.txt",
        &["--by", "patterns", "--hours", "24"],
    ),
    ("edge", "edge-calls.txt", &["--by", "calls"]),
    ("edge", "edge-calls.json", &["--by", "calls", "--json"]),
    (
        "edge",
        "edge-calls-retried.txt",
        &["--by", "calls", "--retried"],
    ),
    (
        "edge",
        "edge-calls-large.txt",
        &["--by", "calls", "--larger-than", "50k"],
    ),
    (
        "edge",
        "edge-calls-failed.txt",
        &["--by", "calls", "--failed"],
    ),
    (
        "edge",
        "edge-calls-repl.txt",
        &["--by", "calls", "--tool", "repl"],
    ),
    (
        "edge",
        "edge-calls-slow.json",
        &["--by", "calls", "--slower-than", "1500ms", "--json"],
    ),
    ("edge", "edge-patterns.txt", &["--by", "patterns"]),
    (
        "edge",
        "edge-patterns.json",
        &["--by", "patterns", "--json"],
    ),
    ("edge", "edge-output.txt", &["--by", "output"]),
    ("edge", "edge-output.json", &["--by", "output", "--json"]),
    ("edge", "edge-retries.txt", &["--by", "retries"]),
    ("edge", "edge-retries.json", &["--by", "retries", "--json"]),
    ("edge", "edge-repl.txt", &["--by", "repl"]),
    ("edge", "edge-repl.json", &["--by", "repl", "--json"]),
    ("edge", "edge-chains.txt", &["--by", "chains"]),
    ("edge", "edge-chains.json", &["--by", "chains", "--json"]),
    ("edge", "edge-failures.txt", &["--by", "failures"]),
    (
        "edge",
        "edge-failures.json",
        &["--by", "failures", "--json"],
    ),
    ("edge", "edge-scripts.txt", &["--by", "scripts"]),
    ("edge", "edge-scripts.json", &["--by", "scripts", "--json"]),
    ("edge", "edge-gates.txt", &["--by", "gates"]),
    ("edge", "edge-gates.json", &["--by", "gates", "--json"]),
];

#[test]
fn matches_the_typescript_output() -> anyhow::Result<()> {
    for (set, golden, args) in CASES {
        let want = fs::read_to_string(golden_dir().join("views").join(golden))?;
        let out = run(set, args)?;
        assert!(
            out.status.success(),
            "{golden}: exit {:?}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8(out.stdout)?, want, "{golden}");
    }
    Ok(())
}

#[rstest]
#[case(&["--by", "total", "--failed"], "the filters need --by calls")]
#[case(&["--by", "commands", "--retried"], "the filters need --by calls")]
#[case(&["--slower-than", "soon", "--by", "commands"], "--slower-than takes a duration")]
#[case(&["--tool", "perl", "--by", "total"], "usage: overbridge history")]
#[case(&["--by", "nonsense"], "usage: overbridge history")]
fn rejects_what_the_typescript_command_rejects(
    #[case] args: &[&str],
    #[case] message: &str,
) -> anyhow::Result<()> {
    let out = run("perf", args)?;
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr)?;
    assert!(err.contains(message), "{err}");
    Ok(())
}
