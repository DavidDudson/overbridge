use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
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

/// A repo whose one commit holds `f.txt`.
fn committed(text: &str) -> Res<TempDir> {
    let dir = TempDir::new()?;
    let path = dir.path();
    git(path, &["init", "-q"], "")?;
    git(path, &["config", "user.email", "t@example.com"], "")?;
    git(path, &["config", "user.name", "t"], "")?;
    fs::write(path.join("f.txt"), text)?;
    git(path, &["add", "."], "")?;
    git(path, &["commit", "-q", "-m", "base"], "")?;
    Ok(dir)
}

/// Committed 20-line file with lines 2 and 19 then changed: two hunks.
fn repo() -> Res<TempDir> {
    let mut text = String::new();
    for no in 1..=LINES {
        writeln!(text, "line {no}")?;
    }
    let dir = committed(&text)?;
    let changed = text
        .replace("line 2\n", "second\n")
        .replace("line 19\n", "nineteenth\n");
    fs::write(dir.path().join("f.txt"), changed)?;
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
fn a_file_without_a_final_newline_keeps_it_that_way() -> Res<()> {
    let dir = committed("one\ntwo")?;
    let path = dir.path();
    fs::write(path.join("f.txt"), "one\nTWO")?;

    apply(path, PatchAction::Stage, &hunk(path, false, 0)?)?;
    assert_eq!(git(path, &["show", ":f.txt"], "")?, "one\nTWO");
    apply(path, PatchAction::Unstage, &hunk(path, true, 0)?)?;
    assert_eq!(git(path, &["show", ":f.txt"], "")?, "one\ntwo");
    apply(path, PatchAction::Revert, &hunk(path, false, 0)?)?;
    assert_eq!(fs::read_to_string(path.join("f.txt"))?, "one\ntwo");
    Ok(())
}

fn tracked(dir: &Path) -> Res<String> {
    git(dir, &["ls-files", "--stage"], "")
}

#[test]
fn stage_unstage_and_revert_an_added_file() -> Res<()> {
    let dir = committed("x\n")?;
    let path = dir.path();
    let added = path.join("new.sh");
    fs::write(&added, "echo\n")?;
    fs::set_permissions(&added, fs::Permissions::from_mode(0o755))?;
    git(path, &["add", "--intent-to-add", "new.sh"], "")?;

    apply(path, PatchAction::Stage, &hunk(path, false, 0)?)?;
    assert!(tracked(path)?.contains("100755 "), "{}", tracked(path)?);
    assert_eq!(git(path, &["show", ":new.sh"], "")?, "echo\n");
    apply(path, PatchAction::Unstage, &hunk(path, true, 0)?)?;
    assert!(!tracked(path)?.contains("new.sh"));
    git(path, &["add", "--intent-to-add", "new.sh"], "")?;
    apply(path, PatchAction::Revert, &hunk(path, false, 0)?)?;
    assert!(!added.exists() && !path.join("dev").exists());
    Ok(())
}

#[test]
fn stage_unstage_and_revert_a_deleted_file() -> Res<()> {
    let dir = committed("x\n")?;
    let path = dir.path();
    fs::remove_file(path.join("f.txt"))?;

    apply(path, PatchAction::Stage, &hunk(path, false, 0)?)?;
    assert_eq!(tracked(path)?, "");
    apply(path, PatchAction::Unstage, &hunk(path, true, 0)?)?;
    assert!(tracked(path)?.contains("\tf.txt"), "{}", tracked(path)?);
    apply(path, PatchAction::Revert, &hunk(path, false, 0)?)?;
    assert_eq!(fs::read_to_string(path.join("f.txt"))?, "x\n");
    assert!(!path.join("dev").exists());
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
