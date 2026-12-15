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

fn run(args: &[&str]) -> anyhow::Result<std::process::Output> {
    let perf = golden_dir().join("perf");
    Ok(Command::cargo_bin("ob-history")?
        .arg("--meta")
        .arg(perf.join("meta"))
        .arg("--deps")
        .arg(perf.join("deps.json"))
        .args(["--now-ms", NOW])
        .args(args)
        .output()?)
}

#[rstest]
#[case("summary.txt", &[])]
#[case("summary.json", &["--json"])]
#[case("summary-alpha.txt", &["--ws", "alpha"])]
#[case("summary-24h.txt", &["--hours", "24"])]
#[case("total.txt", &["--by", "total"])]
#[case("total.json", &["--by", "total", "--json"])]
#[case("commands.txt", &["--by", "commands"])]
#[case("commands.json", &["--by", "commands", "--json"])]
#[case("commands-slow.txt", &["--by", "commands", "--slower-than", "10s"])]
#[case("commands-failed.txt", &["--by", "commands", "--failed"])]
#[case("repo.txt", &["--by", "repo"])]
#[case("repo.json", &["--by", "repo", "--json"])]
#[case("repo-24h.txt", &["--by", "repo", "--hours", "24"])]
fn matches_the_typescript_output(
    #[case] golden: &str,
    #[case] args: &[&str],
) -> anyhow::Result<()> {
    let want = fs::read_to_string(golden_dir().join("views").join(golden))?;
    let out = run(args)?;
    assert!(
        out.status.success(),
        "exit {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8(out.stdout)?, want);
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
    let out = run(args)?;
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr)?;
    assert!(err.contains(message), "{err}");
    Ok(())
}
