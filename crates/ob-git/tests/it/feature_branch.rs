use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::support::git;
use ob_git::on_feature_branch;
use tempfile::TempDir;

const LIMIT: Duration = Duration::from_secs(10);

fn path_text(path: &Path) -> io::Result<&str> {
    path.to_str()
        .ok_or_else(|| io::Error::other("path is not UTF-8"))
}

fn root_with_app() -> io::Result<TempDir> {
    let root = TempDir::new()?;
    let bare = root.path().join(".bare").join("app.git");
    let seed = root.path().join("seed");
    fs::create_dir_all(&bare)?;
    git(&bare, &["init", "--bare", "--initial-branch=main", "."])?;
    git(
        root.path(),
        &["clone", "--quiet", path_text(&bare)?, "seed"],
    )?;
    git(&seed, &["checkout", "-b", "main"])?;
    fs::write(seed.join("a.txt"), "one\n")?;
    git(&seed, &["add", "-A"])?;
    git(&seed, &["commit", "--quiet", "-m", "first"])?;
    git(&seed, &["push", "--quiet", "origin", "main"])?;

    Ok(root)
}

fn worktree(root: &Path, ws: &str, args: &[&str]) -> io::Result<PathBuf> {
    let bare = root.join(".bare").join("app.git");
    let dir = root.join(ws).join("app");
    let mut all = vec!["worktree", "add", "--quiet", path_text(&dir)?];
    all.extend_from_slice(args);
    git(&bare, &all)?;

    Ok(dir)
}

#[test]
fn a_checkout_on_its_own_branch_is_on_a_feature_branch() -> io::Result<()> {
    let root = root_with_app()?;
    let dir = worktree(root.path(), "ws1", &["-b", "feat/one", "main"])?;

    assert!(on_feature_branch(root.path(), "app", &dir, LIMIT));

    Ok(())
}

#[test]
fn a_checkout_on_the_default_branch_is_not() -> io::Result<()> {
    let root = root_with_app()?;
    let dir = worktree(root.path(), "ws1", &["main"])?;

    assert!(!on_feature_branch(root.path(), "app", &dir, LIMIT));

    Ok(())
}

#[test]
fn a_detached_checkout_is_not() -> io::Result<()> {
    let root = root_with_app()?;
    let dir = worktree(root.path(), "ws1", &["--detach", "main"])?;

    assert!(!on_feature_branch(root.path(), "app", &dir, LIMIT));

    Ok(())
}

#[test]
fn a_missing_checkout_or_bare_clone_is_not() -> io::Result<()> {
    let root = root_with_app()?;
    let dir = worktree(root.path(), "ws1", &["-b", "feat/one", "main"])?;

    let gone = root.path().join("gone").join("app");

    assert!(!on_feature_branch(root.path(), "app", &gone, LIMIT));
    assert!(!on_feature_branch(root.path(), "other", &dir, LIMIT));

    Ok(())
}
