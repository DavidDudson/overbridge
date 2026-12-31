//! `ob` serving a refresh client appends its job row, and `ob history --by jobs` lists it.

use std::error::Error;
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

/// Holds the fixture `top-root` (workspace `ws`).
fn root() -> Result<tempfile::TempDir, Box<dyn Error>> {
    let dir = temp_dir()?;
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ob-refresh/tests/golden/top-root");
    let root = dir.path().canonicalize()?.join("root");

    copy(&top, &root)?;
    std::fs::write(root.join("config.yml"), "version: 1\n")?;

    Ok(dir)
}

fn ob(root: &Path) -> Result<Command, Box<dyn Error>> {
    let mut cmd = Command::cargo_bin("ob")?;
    cmd.env("OVERBRIDGE_ROOT", root)
        .env_remove("OVERBRIDGE_NAME");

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
#[case(&["top", "refresh", "--ws", "ws"], "top-refresh", 1, "error")]
#[case(&["worklist", "refresh"], "worklist-refresh", 1, "error")]
fn a_served_refresh_records_its_job_row(
    #[case] args: &[&str],
    #[case] job: &str,
    #[case] exit: i32,
    #[case] outcome: &str,
) -> Res {
    let dir = root()?;
    let root = dir.path().canonicalize()?.join("root");

    ob(&root)?.args(args).assert().code(exit);

    let written = rows(&root)?;
    let row = written.first().ok_or("no job row written")?;

    assert_eq!(written.len(), 1);
    assert_eq!(row["job"], job);
    assert_eq!(row["kind"], "job");
    assert_eq!(row["impl"], "rust");
    assert_eq!(row["outcome"], outcome);
    assert_eq!(row["exit"], exit);
    assert!(row["ms"].is_u64() && row["cpuMs"].is_u64());
    assert_eq!(
        (row["children"].as_u64(), row["gh"].as_u64()),
        (Some(0), Some(0))
    );

    ob(&root)?
        .args(["history", "--by", "jobs"])
        .assert()
        .success()
        .stdout(predicate::str::contains(job));

    Ok(())
}

#[test]
fn a_declined_refresh_writes_no_row_here() -> Res {
    let dir = root()?;
    let root = dir.path().canonicalize()?.join("root");

    // no `--ws` and no bound workspace: the refresh declines and nothing else owns `top refresh`
    ob(&root)?.args(["top", "refresh"]).assert().code(1);

    assert!(!root.join(".overbridge/job-history/server.jsonl").exists());

    Ok(())
}
