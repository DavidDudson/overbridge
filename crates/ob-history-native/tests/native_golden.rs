//! The in-process entry (`ob`, the MCP server) must print the bytes of the `ob-history` goldens.
//!
//! It reads prices, working hours and claims from the set's `config.yml` and `state.json` instead of a deps file.

use std::fs;
use std::path::PathBuf;

use pretty_assertions::assert_eq;

const NOW: &str = "1760000000000";

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("ob-history")
        .join("tests")
        .join("golden")
}

/// Golden file and arguments, per fixture set: `perf` is the shared perf fixture, `edge` the hand-built one.
const CASES: &[(&str, &str, &[&str])] = &[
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
    ("perf", "usage.txt", &["--by", "usage"]),
    ("perf", "usage.json", &["--by", "usage", "--json"]),
    (
        "perf",
        "usage-alpha.txt",
        &["--by", "usage", "--ws", "alpha"],
    ),
    ("perf", "usage-24h.txt", &["--by", "usage", "--hours", "24"]),
    ("perf", "machine.txt", &["--by", "machine"]),
    ("perf", "machine.json", &["--by", "machine", "--json"]),
    (
        "perf",
        "machine-24h.txt",
        &["--by", "machine", "--hours", "24"],
    ),
    ("perf", "reviews.txt", &["--by", "reviews"]),
    ("perf", "reviews.json", &["--by", "reviews", "--json"]),
    (
        "perf",
        "reviews-24h.txt",
        &["--by", "reviews", "--hours", "24"],
    ),
    ("perf", "prs.txt", &["--by", "prs"]),
    ("perf", "prs.json", &["--by", "prs", "--json"]),
    ("perf", "prs-24h.txt", &["--by", "prs", "--hours", "24"]),
    ("perf", "prs-alpha.txt", &["--by", "prs", "--ws", "alpha"]),
    ("idle", "idle.txt", &["--idle"]),
    ("idle", "idle.json", &["--idle", "--json"]),
    ("claimed", "claimed-prs.txt", &["--by", "prs"]),
    ("claimed", "claimed-prs.json", &["--by", "prs", "--json"]),
    (
        "claimed",
        "claimed-prs-24h.txt",
        &["--by", "prs", "--hours", "24"],
    ),
];

#[test]
fn the_native_entry_prints_the_same_bytes() {
    let now: f64 = NOW.parse().unwrap();

    for (set, golden, args) in CASES {
        let want = fs::read_to_string(golden_dir().join("views").join(golden)).unwrap();
        let argv: Vec<String> = std::iter::once("history")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        let meta = golden_dir().join(set).join("meta");

        let held = |ws: &str| {
            let text = fs::read_to_string(meta.join(format!("top/{ws}.json"))).ok()?;

            serde_json::from_str(&text).ok()
        };

        assert_eq!(
            // the goldens fix the machine's UTC offset at 0
            ob_history_native::serve_probing(
                &argv,
                &meta,
                now,
                &ob_history_native::Probe {
                    offset: &|| Some(0.0),
                    // no worktree is checked out in a fixture: the slug is the earlier snapshot's
                    slug: &|_| None,
                    tops: &held,
                },
                ob_provider_all::PROVIDERS.vocabulary()
            ),
            Some(want),
            "{golden}"
        );
    }
}
