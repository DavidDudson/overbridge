//! Pins text and JSON byte for byte, one case per view, over the frozen perf fixtures; edit the
//! golden files by hand.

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
    // a set with its own deps file (its queue has no max-parallel) uses it
    let own = golden.join(set).join("deps.json");
    let deps = if own.exists() {
        own
    } else {
        golden.join("perf").join("deps.json")
    };
    Ok(Command::cargo_bin("ob-history")?
        .arg("--meta")
        .arg(golden.join(set).join("meta"))
        .arg("--deps")
        .arg(deps)
        .args(["--now-ms", NOW])
        .args(args)
        .output()?)
}

/// Golden file and arguments, per fixture set: `perf` is the shared perf fixture, `edge` the hand-built one.
const CASES: &[(&str, &str, &[&str])] = &[
    ("rec", "rec-asks.txt", &["--by", "asks"]),
    ("rec", "rec-asks.json", &["--by", "asks", "--json"]),
    ("rec", "rec-recommended.txt", &["--by", "recommended"]),
    (
        "rec",
        "rec-recommended.json",
        &["--by", "recommended", "--json"],
    ),
    ("perf", "summary.txt", &[]),
    ("perf", "summary.json", &["--json"]),
    ("perf", "summary-alpha.txt", &["--ws", "alpha"]),
    ("perf", "summary-24h.txt", &["--hours", "24"]),
    ("perf", "total.txt", &["--by", "total"]),
    ("perf", "total.json", &["--by", "total", "--json"]),
    ("perf", "type.txt", &["--by", "type"]),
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
    ("perf", "flaky.txt", &["--by", "flaky"]),
    ("perf", "flaky.json", &["--by", "flaky", "--json"]),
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
    ("perf", "cache.txt", &["--by", "cache"]),
    ("perf", "cache.json", &["--by", "cache", "--json"]),
    ("perf", "blocked.txt", &["--by", "blocked"]),
    ("perf", "blocked.json", &["--by", "blocked", "--json"]),
    ("perf", "context.txt", &["--by", "context"]),
    ("perf", "context.json", &["--by", "context", "--json"]),
    ("perf", "denials.txt", &["--by", "denials"]),
    ("perf", "denials.json", &["--by", "denials", "--json"]),
    ("perf", "jobs-none.txt", &["--by", "jobs"]),
    ("rec", "rec-cache.txt", &["--by", "cache"]),
    ("rec", "rec-cache.json", &["--by", "cache", "--json"]),
    ("rec", "rec-blocked.txt", &["--by", "blocked"]),
    ("rec", "rec-blocked.json", &["--by", "blocked", "--json"]),
    (
        "rec",
        "rec-blocked-rb.txt",
        &["--by", "blocked", "--ws", "rb"],
    ),
    ("rec", "rec-context.txt", &["--by", "context"]),
    ("rec", "rec-context.json", &["--by", "context", "--json"]),
    ("rec", "rec-denials.txt", &["--by", "denials"]),
    ("rec", "rec-denials.json", &["--by", "denials", "--json"]),
    ("rec", "rec-queue.txt", &["--by", "queue"]),
    ("rec", "rec-queue.json", &["--by", "queue", "--json"]),
    ("rec", "rec-queue-rb.txt", &["--by", "queue", "--ws", "rb"]),
    ("rec", "rec-jobs.txt", &["--by", "jobs"]),
    ("rec", "rec-jobs.json", &["--by", "jobs", "--json"]),
    ("rec", "rec-jobs-3h.txt", &["--by", "jobs", "--hours", "3"]),
    (
        "rec",
        "rec-jobs-3h.json",
        &["--by", "jobs", "--hours", "3", "--json"],
    ),
    ("rec", "rec-jobs-1h.txt", &["--by", "jobs", "--hours", "1"]),
    ("perf", "errors.txt", &["--by", "errors"]),
    ("perf", "errors.json", &["--by", "errors", "--json"]),
    (
        "perf",
        "errors-24h.txt",
        &["--by", "errors", "--hours", "24"],
    ),
    ("perf", "skills.txt", &["--by", "skills"]),
    ("perf", "skills.json", &["--by", "skills", "--json"]),
    (
        "perf",
        "skills-alpha.txt",
        &["--by", "skills", "--ws", "alpha"],
    ),
    ("edge", "edge-errors.txt", &["--by", "errors"]),
    ("edge", "edge-skills.txt", &["--by", "skills"]),
    ("edge", "edge-skills.json", &["--by", "skills", "--json"]),
    ("perf", "prs.txt", &["--by", "prs"]),
    ("perf", "prs.json", &["--by", "prs", "--json"]),
    ("perf", "prs-alpha.txt", &["--by", "prs", "--ws", "alpha"]),
    ("perf", "prs-24h.txt", &["--by", "prs", "--hours", "24"]),
    (
        "perf",
        "prs-96h.json",
        &["--by", "prs", "--hours", "96", "--json"],
    ),
    ("perf", "usage.txt", &["--by", "usage"]),
    ("perf", "usage.json", &["--by", "usage", "--json"]),
    (
        "perf",
        "usage-alpha.txt",
        &["--by", "usage", "--ws", "alpha"],
    ),
    ("perf", "usage-24h.txt", &["--by", "usage", "--hours", "24"]),
    ("perf", "usage-1h.txt", &["--by", "usage", "--hours", "1"]),
    ("perf", "machine.txt", &["--by", "machine"]),
    ("perf", "machine.json", &["--by", "machine", "--json"]),
    (
        "perf",
        "machine-24h.txt",
        &["--by", "machine", "--hours", "24"],
    ),
    (
        "perf",
        "machine-1h.json",
        &["--by", "machine", "--hours", "1", "--json"],
    ),
    ("perf", "reviews.txt", &["--by", "reviews"]),
    ("perf", "reviews.json", &["--by", "reviews", "--json"]),
    (
        "perf",
        "reviews-24h.txt",
        &["--by", "reviews", "--hours", "24"],
    ),
    (
        "perf",
        "reviews-1h.txt",
        &["--by", "reviews", "--hours", "1"],
    ),
    ("edge", "edge-prs.txt", &["--by", "prs"]),
    ("edge", "edge-prs.json", &["--by", "prs", "--json"]),
    ("edge", "edge-usage.txt", &["--by", "usage"]),
    ("edge", "edge-usage.json", &["--by", "usage", "--json"]),
    ("edge", "edge-machine.txt", &["--by", "machine"]),
    ("edge", "edge-machine.json", &["--by", "machine", "--json"]),
    ("edge", "edge-reviews.txt", &["--by", "reviews"]),
    ("edge", "edge-reviews.json", &["--by", "reviews", "--json"]),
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

/// A stage left just before the window must still be known inside it.
#[test]
fn a_windowed_pr_row_counts_loops_over_the_whole_history() -> anyhow::Result<()> {
    let meta = tempfile::tempdir()?;
    let now: f64 = NOW.parse()?;
    let start = now - 3_600_000.0;
    let stage =
        |at: f64, stage: &str| serde_json::json!({"at": at, "kind": "stage", "stage": stage});
    let lines = [
        stage(start - 60_000.0, "ci-fix"),
        stage(start - 10_000.0, "ci"),
        stage(start + 10_000.0, "ci-fix"),
        serde_json::json!({"at": start + 20_000.0, "kind": "check", "repo": "overbridge",
            "command": "cargo test", "cls": "test", "queuedMs": 0, "runMs": 1, "exit": 1}),
        serde_json::json!({"at": start + 30_000.0, "kind": "check", "repo": "overbridge",
            "command": "cargo test", "cls": "test", "queuedMs": 0, "runMs": 1, "exit": 0}),
    ];
    let history = meta.path().join("history");

    fs::create_dir_all(&history)?;
    fs::write(
        history.join("alpha.jsonl"),
        lines.map(|line| line.to_string()).join("\n") + "\n",
    )?;
    let out = Command::cargo_bin("ob-history")?
        .arg("--meta")
        .arg(meta.path())
        .arg("--deps")
        .arg(golden_dir().join("perf").join("deps.json"))
        .args(["--now-ms", NOW, "--by", "prs", "--hours", "1", "--json"])
        .output()?;
    let printed: serde_json::Value = serde_json::from_slice(&out.stdout)?;

    assert_eq!(printed["prs"][0]["loops"], 0);
    Ok(())
}
