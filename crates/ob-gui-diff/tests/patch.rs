//! `hunk_patch` against real git: a hunk is staged, unstaged and reverted alone in a throwaway repository.

use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use ob_diff::parse_diff;
use ob_gui_diff::{PatchAction, hunk_patch};
use pretty_assertions::assert_eq;
use tempfile::TempDir;

type Res<Value> = Result<Value, Box<dyn Error>>;

fn git(dir: &Path, words: &[&str], stdin: &str) -> Res<String> {
    let mut child = Command::new("git")
        .current_dir(dir)
        .args(words)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .ok_or("no stdin")?
        .write_all(stdin.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err(format!("git {words:?}: {}", String::from_utf8_lossy(&out.stderr)).into());
    }
    Ok(String::from_utf8(out.stdout)?)
}

const LINES: usize = 20;

/// A repository with a committed 20-line file whose line 2 and line 19 are then changed: two hunks.
fn repo() -> Res<TempDir> {
    let dir = TempDir::new()?;
    let path = dir.path();
    git(path, &["init", "-q"], "")?;
    git(path, &["config", "user.email", "t@example.com"], "")?;
    git(path, &["config", "user.name", "t"], "")?;
    let mut text = String::new();
    for no in 1..=LINES {
        writeln!(text, "line {no}")?;
    }
    fs::write(path.join("f.txt"), &text)?;
    git(path, &["add", "."], "")?;
    git(path, &["commit", "-q", "-m", "base"], "")?;
    let changed = text
        .replace("line 2\n", "second\n")
        .replace("line 19\n", "nineteenth\n");
    fs::write(path.join("f.txt"), changed)?;
    Ok(dir)
}

fn apply(dir: &Path, action: PatchAction, patch: &str) -> Res<()> {
    let args: &[&str] = match action {
        PatchAction::Stage => &["apply", "--cached", "--recount", "-"],
        PatchAction::Unstage => &["apply", "--cached", "--reverse", "--recount", "-"],
        PatchAction::Revert => &["apply", "--reverse", "--recount", "-"],
    };
    git(dir, args, patch).map(drop)
}

fn hunk(dir: &Path, cached: bool, index: usize) -> Res<String> {
    let words: &[&str] = if cached {
        &["diff", "--cached"]
    } else {
        &["diff"]
    };
    let files = parse_diff(&git(dir, words, "")?)?;
    let file = files.first().ok_or("no file in the diff")?;
    hunk_patch(file, index).ok_or_else(|| "no patch".into())
}

#[test]
fn stage_unstage_and_revert_one_hunk() -> Res<()> {
    let dir = repo()?;
    let path = dir.path();

    apply(path, PatchAction::Stage, &hunk(path, false, 1)?)?;
    let staged = git(path, &["diff", "--cached", "--unified=0"], "")?;
    assert!(
        staged.contains("+nineteenth") && !staged.contains("+second"),
        "{staged}"
    );

    apply(path, PatchAction::Unstage, &hunk(path, true, 0)?)?;
    assert_eq!(git(path, &["diff", "--cached"], "")?, "");

    apply(path, PatchAction::Revert, &hunk(path, false, 0)?)?;
    let text = fs::read_to_string(path.join("f.txt"))?;
    assert!(
        text.contains("line 2\n") && text.contains("nineteenth\n"),
        "{text}"
    );
    Ok(())
}

#[test]
fn a_file_without_a_final_newline_fails_loudly_and_changes_nothing() -> Res<()> {
    let dir = TempDir::new()?;
    let path = dir.path();
    git(path, &["init", "-q"], "")?;
    git(path, &["config", "user.email", "t@example.com"], "")?;
    git(path, &["config", "user.name", "t"], "")?;
    fs::write(path.join("f.txt"), "one\ntwo")?;
    git(path, &["add", "."], "")?;
    git(path, &["commit", "-q", "-m", "base"], "")?;
    fs::write(path.join("f.txt"), "one\nTWO")?;
    // ob-diff drops the "\ No newline at end of file" marker, so the patch cannot carry it: git refuses it.
    assert!(apply(path, PatchAction::Stage, &hunk(path, false, 0)?).is_err());
    assert_eq!(git(path, &["show", ":f.txt"], "")?, "one\ntwo");
    Ok(())
}

#[test]
fn a_stale_hunk_applies_nowhere() -> Res<()> {
    let dir = repo()?;
    let path = dir.path();
    let stale = hunk(path, false, 0)?;
    fs::write(path.join("f.txt"), "unrelated\n")?;
    assert!(apply(path, PatchAction::Revert, &stale).is_err());
    assert_eq!(fs::read_to_string(path.join("f.txt"))?, "unrelated\n");
    Ok(())
}
