//! The files `check --changed` scopes a Cargo run by, read from a real repository.

use std::path::Path;
use std::process::Command;

use pretty_assertions::assert_eq;

use super::changed_since;

fn git(dir: &Path, args: &[&str]) -> std::io::Result<()> {
    let done = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()?;

    assert!(done.status.success(), "git {args:?}: {done:?}");

    Ok(())
}

#[test]
fn changes_cover_commits_edits_renames_and_untracked_files() -> std::io::Result<()> {
    let repo = tempfile::tempdir()?;
    let dir = repo.path();
    let put = |name: &str, text: &str| std::fs::write(dir.join(name), text);

    git(dir, &["init", "--quiet", "--initial-branch=main"])?;
    put(".gitignore", "ignored\n")?;
    put("edited", "one")?;
    put("moved", "two")?;
    put("untouched", "three")?;
    git(dir, &["add", "."])?;
    git(dir, &["commit", "--quiet", "-m", "base"])?;
    git(dir, &["checkout", "--quiet", "-b", "topic"])?;
    git(dir, &["mv", "moved", "renamed"])?;
    git(dir, &["commit", "--quiet", "-m", "rename"])?;
    put("edited", "changed")?;
    put("new file", "four")?;
    put("ignored", "five")?;

    let mut got = changed_since(dir, "main").unwrap_or_default();
    got.sort();

    assert_eq!(got, ["edited", "moved", "new file", "renamed"]);
    assert_eq!(changed_since(dir, "no-such-ref"), None);

    Ok(())
}
