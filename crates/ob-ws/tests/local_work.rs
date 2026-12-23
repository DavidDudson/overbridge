//! The local-only work of a workspace, read from real repositories.
#![expect(clippy::unwrap_used, reason = "test setup")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use ob_proto::gui::{LocalFile, LocalWork, SafeWork};
use ob_ws::{LocalClaim, LocalGit, SystemLocalGit, local_work, snapshots};
use pretty_assertions::{assert_eq, assert_ne};

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.test",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");

    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A workspace `w1` holding a worktree `app` on branch `feat`, with one pushed commit past `main`.
fn world(root: &Path) -> (PathBuf, PathBuf) {
    let origin = root.join("origin.git");
    git(root, &["init", "--bare", "-b", "main", "origin.git"]);
    let bare = root.join("app.git");
    git(root, &["init", "--bare", "-b", "main", "app.git"]);
    git(
        &bare,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    let dir = root.join("w1");
    let wt = dir.join("app");
    git(
        &bare,
        &[
            "worktree",
            "add",
            "--orphan",
            "-b",
            "main",
            wt.to_str().unwrap(),
        ],
    );
    fs::write(wt.join("kept.txt"), "one\ntwo\n").unwrap();
    fs::write(wt.join(".gitignore"), "ignored.txt\n").unwrap();
    git(&wt, &["add", "-A"]);
    git(&wt, &["commit", "-qm", "base"]);
    git(&wt, &["push", "-q", "origin", "main"]);
    git(&wt, &["switch", "-qc", "feat"]);
    git(&wt, &["commit", "-qm", "pushed", "--allow-empty"]);
    git(&wt, &["push", "-q", "origin", "feat"]);
    git(&wt, &["fetch", "-q", "origin"]);

    (dir, wt)
}

fn read(git: &impl LocalGit, dir: &Path) -> LocalWork {
    let claims = [LocalClaim {
        repo: "app".to_owned(),
        pr: Some(7),
        base: None,
    }];

    local_work("w1", snapshots(git, dir, &claims))
}

fn file(path: &str, added: Option<u64>, removed: Option<u64>) -> LocalFile {
    LocalFile {
        path: path.to_owned(),
        added,
        removed,
    }
}

#[test]
fn every_kind_of_local_work_is_listed() {
    let root = tempfile::tempdir().unwrap();
    let (dir, wt) = world(root.path());
    git(&wt, &["commit", "-qm", "local only", "--allow-empty"]);
    fs::write(wt.join("kept.txt"), "one\nthree\nfour\n").unwrap();
    fs::write(wt.join("new file.txt"), "a\nb\n").unwrap();
    fs::write(wt.join("blob.bin"), [0_u8, 1, 2]).unwrap();
    fs::write(wt.join("ignored.txt"), "secret\n").unwrap();
    let status = git(&wt, &["status", "--porcelain"]);

    let work = read(&SystemLocalGit, &dir);
    let repo = &work.repos[0];

    assert_eq!(repo.branch.as_deref(), Some("feat"));
    assert_eq!(
        repo.commits
            .iter()
            .map(|commit| commit.subject.as_str())
            .collect::<Vec<_>>(),
        ["local only"]
    );
    assert_eq!(repo.uncommitted, [file("kept.txt", Some(2), Some(1))]);
    assert_eq!(
        repo.untracked,
        [
            file("blob.bin", None, None),
            file("new file.txt", Some(2), Some(0))
        ]
    );
    assert_eq!(
        repo.safe,
        SafeWork {
            commits: Some(1),
            pr: Some(7)
        }
    );
    assert_eq!(repo.blocked, None);
    assert_eq!(
        git(&wt, &["status", "--porcelain"]),
        status,
        "the index is untouched"
    );
}

#[test]
fn the_digest_moves_with_the_files() {
    let root = tempfile::tempdir().unwrap();
    let (dir, wt) = world(root.path());
    let clean = read(&SystemLocalGit, &dir).digest;
    assert_eq!(read(&SystemLocalGit, &dir).digest, clean);

    fs::write(wt.join("kept.txt"), "edited\n").unwrap();

    assert_ne!(read(&SystemLocalGit, &dir).digest, clean);
}

#[test]
fn a_nested_repository_blocks_the_repo() {
    let root = tempfile::tempdir().unwrap();
    let (dir, wt) = world(root.path());
    git(&wt, &["init", "-q", "inner"]);
    git(&wt.join("inner"), &["commit", "-qm", "x", "--allow-empty"]);

    assert_eq!(
        read(&SystemLocalGit, &dir).repos[0].blocked.as_deref(),
        Some("inner/ is a repository of its own")
    );
}

/// Git that cannot list untracked files.
struct NoListing;

impl LocalGit for NoListing {
    fn output(&self, wt: &Path, args: &[&str]) -> Option<String> {
        (args.first() != Some(&"ls-files"))
            .then(|| SystemLocalGit.output(wt, args))
            .flatten()
    }

    fn tree(&self, wt: &Path) -> Option<String> {
        SystemLocalGit.tree(wt)
    }
}

#[test]
fn a_staged_file_gone_from_disk_blocks_the_repo() {
    let root = tempfile::tempdir().unwrap();
    let (dir, wt) = world(root.path());
    fs::write(wt.join("staged.txt"), "only in the index\n").unwrap();
    git(&wt, &["add", "staged.txt"]);
    fs::remove_file(wt.join("staged.txt")).unwrap();

    assert_eq!(
        read(&SystemLocalGit, &dir).repos[0].blocked.as_deref(),
        Some("a staged change is not in the files on disk")
    );
}

#[test]
fn an_unpushed_commit_that_moves_a_submodule_blocks_the_repo() {
    let root = tempfile::tempdir().unwrap();
    let (dir, wt) = world(root.path());
    let head = git(&wt, &["rev-parse", "HEAD"]);
    let entry = format!("160000,{},sub", head.trim());
    git(&wt, &["update-index", "--add", "--cacheinfo", &entry]);
    git(&wt, &["commit", "-qm", "bump"]);
    fs::create_dir_all(wt.join("sub")).unwrap();

    assert_eq!(
        read(&SystemLocalGit, &dir).repos[0].blocked.as_deref(),
        Some("an unpushed commit moves a submodule")
    );
}

#[test]
fn a_failed_read_blocks_the_repo_instead_of_reading_clean() {
    let root = tempfile::tempdir().unwrap();
    let (dir, _wt) = world(root.path());

    assert_eq!(
        read(&NoListing, &dir).repos[0].blocked.as_deref(),
        Some("git ls-files failed")
    );
}
