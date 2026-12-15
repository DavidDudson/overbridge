//! `ob-history` against what the TypeScript `overbridge history` printed over the same fixture set
//! (regenerate with `bun tools/history-golden.ts`).

use std::fs;
use std::path::PathBuf;

use assert_cmd::Command;
use pretty_assertions::assert_eq;
use rstest::rstest;

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
}

#[rstest]
#[case("hooks.txt", &["--by", "hooks"])]
#[case("hooks.json", &["--by", "hooks", "--json"])]
#[case("hooks-alpha.txt", &["--by", "hooks", "--ws", "alpha"])]
fn matches_the_typescript_output(
    #[case] golden: &str,
    #[case] args: &[&str],
) -> anyhow::Result<()> {
    let want = fs::read_to_string(golden_dir().join(golden))?;
    let out = Command::cargo_bin("ob-history")?
        .arg("--meta")
        .arg(golden_dir().join("meta"))
        .args(args)
        .output()?;
    assert!(out.status.success(), "exit {:?}", out.status);
    assert_eq!(String::from_utf8(out.stdout)?, want);
    Ok(())
}

#[test]
fn a_window_drops_older_runs() -> anyhow::Result<()> {
    // fixture runs span 120 s from 1_760_000_000_000; keep the last 10 s only
    let out = Command::cargo_bin("ob-history")?
        .arg("--meta")
        .arg(golden_dir().join("meta"))
        .args([
            "--by",
            "hooks",
            "--json",
            "--ws",
            "alpha",
            "--hours",
            "0.00277",
            "--now-ms",
            "1760000119000",
        ])
        .output()?;
    let json: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let runs: u64 = json["rows"].as_array().map_or(0, |rows| {
        rows.iter().filter_map(|r| r["runs"].as_u64()).sum()
    });
    assert_eq!(runs, 10, "runs 110..=119 have at >= now - 9.972 s");
    Ok(())
}

#[test]
fn an_unported_view_exits_3() -> anyhow::Result<()> {
    Command::cargo_bin("ob-history")?
        .args(["--by", "cache", "--meta"])
        .arg(golden_dir().join("meta"))
        .assert()
        .code(3);
    Ok(())
}

#[rstest]
#[case(&["--hours", "0"], "positive")]
#[case(&["--hours=-2"], "positive")]
#[case(&["--ws", "typo"], "no history for typo")]
fn rejects_what_the_typescript_command_rejects(
    #[case] args: &[&str],
    #[case] message: &str,
) -> anyhow::Result<()> {
    Command::cargo_bin("ob-history")?
        .args(["--by", "hooks", "--meta"])
        .arg(golden_dir().join("meta"))
        .args(args)
        .assert()
        .failure()
        .stderr(predicates::str::contains(message));
    Ok(())
}

#[test]
fn an_unported_view_with_its_own_flags_exits_3() -> anyhow::Result<()> {
    Command::cargo_bin("ob-history")?
        .args(["--by", "cache", "--tool", "bash", "--meta"])
        .arg(golden_dir().join("meta"))
        .assert()
        .code(3);
    Ok(())
}
