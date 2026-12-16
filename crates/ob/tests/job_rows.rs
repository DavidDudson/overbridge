//! `ob` serving a refresh client appends the job row TypeScript's `timedPass` would, and `ob history --by jobs` lists it.

use std::error::Error;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use assert_cmd::Command;
use ob_testkit::temp_dir;
use predicates::prelude::*;
use rstest::rstest;

type Res = Result<(), Box<dyn Error>>;

fn copy(from: &Path, to: &Path) -> Res {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());

        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }

    Ok(())
}

/// A root holding the fixture `top-root` (workspace `ws`) with `rust.cli` on, and a fake TypeScript CLI that exits 3.
fn root() -> Result<(tempfile::TempDir, std::path::PathBuf), Box<dyn Error>> {
    let dir = temp_dir()?;
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ob-cli/tests/golden/top-root");
    let root = dir.path().canonicalize()?.join("root");

    copy(&top, &root)?;
    std::fs::write(root.join("config.yml"), "version: 1\nrust:\n  cli: on\n")?;
    let cli = dir.path().join("fake-overbridge");
    std::fs::write(&cli, "#!/bin/sh\nexit 3\n")?;
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755))?;

    Ok((dir, cli))
}

fn ob(root: &Path, cli: &Path) -> Result<Command, Box<dyn Error>> {
    let mut cmd = Command::cargo_bin("ob")?;
    cmd.env(ob::TS_CLI_VAR, cli)
        .env(ob::CLI_MODE_VAR, "on")
        .env("OVERBRIDGE_ROOT", root)
        .env_remove("OVERBRIDGE_NAME")
        .env_remove(ob::KILL_SWITCH);

    Ok(cmd)
}

fn rows(root: &Path) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    let text = std::fs::read_to_string(root.join(".overbridge/job-history/server.jsonl"))?;

    Ok(text
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?)
}

#[rstest]
#[case(&["top", "refresh", "--ws", "ws"], "top-refresh")]
#[case(&["worklist", "refresh"], "worklist-refresh")]
fn a_served_refresh_records_its_job_row(#[case] args: &[&str], #[case] job: &str) -> Res {
    let (dir, cli) = root()?;
    let root = dir.path().canonicalize()?.join("root");

    ob(&root, &cli)?.args(args).assert().success();

    let written = rows(&root)?;
    let row = written.first().ok_or("no job row written")?;

    assert_eq!(written.len(), 1);
    assert_eq!(row["job"], job);
    assert_eq!(row["kind"], "job");
    assert_eq!(row["impl"], "rust");
    assert_eq!(row["outcome"], "ok");
    assert_eq!(row["exit"], 0);
    assert!(row["ms"].is_u64() && row["cpuMs"].is_u64());
    assert_eq!(
        (row["children"].as_u64(), row["gh"].as_u64()),
        (Some(0), Some(0))
    );

    ob(&root, &cli)?
        .args(["history", "--by", "jobs"])
        .assert()
        .success()
        .stdout(predicate::str::contains(job));

    Ok(())
}

#[test]
fn a_refresh_left_to_typescript_writes_no_row_here() -> Res {
    let (dir, cli) = root()?;
    let root = dir.path().canonicalize()?.join("root");

    // no `--ws` and no bound workspace: the Rust refresh declines, the fake TypeScript CLI answers with exit 3
    ob(&root, &cli)?.args(["top", "refresh"]).assert().code(3);

    assert!(!root.join(".overbridge/job-history/server.jsonl").exists());

    Ok(())
}
