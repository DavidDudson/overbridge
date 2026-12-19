//! The `git` calls behind a check's reuse stamp: bounded child runs, the worktree tree object, ref resolution and the worktree listing.

use std::io::Read as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use ob_checkq::pass::Worktree;
use ob_spawn::wait_within;

/// How long a `git` call that stamps a tree may run.
const GIT_TIMEOUT_MS: u64 = 10_000;
/// How long a `git` call that reads the repo may run (`DEFAULT_TIMEOUT_SECONDS.git`).
const GIT_QUERY_TIMEOUT_MS: u64 = 30_000;
/// The largest `git ls-files` listing read.
const LS_FILES_MAX_BYTES: usize = 256 * 1024 * 1024;

/// The output of a bounded `git` (or other) call, or none when it fails, runs over `timeout_ms` or prints over `max_bytes`.
pub(crate) fn run_bounded(mut cmd: Command, timeout_ms: u64, max_bytes: usize) -> Option<String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child: Child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let reader = thread::spawn(move || {
        let mut buf = Vec::new();
        drop(stdout.by_ref().take(limit).read_to_end(&mut buf));
        buf
    });
    let status = wait_within(&mut child, Duration::from_millis(timeout_ms));
    let bytes = reader.join().ok()?;

    (status?.success() && bytes.len() <= max_bytes)
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

pub(crate) fn git_in(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir);

    cmd
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// `worktreeTree` of `src/turn-snapshot.ts`: the tree object of the worktree as it is now, tracked and untracked files, built in a
/// throwaway index so the repo's own is never touched.
pub(super) fn worktree_tree(dir: &Path) -> Option<String> {
    let tmp = std::env::temp_dir().join(format!(
        "overbridge-turn-{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&tmp).ok()?;
    let index = tmp.join("index");
    let step = |args: &[&str]| {
        let mut cmd = git_in(dir);
        cmd.args(args).env("GIT_INDEX_FILE", &index);

        run_bounded(cmd, GIT_TIMEOUT_MS, 64 * 1024 * 1024)
    };
    // no commit yet: the index then starts empty
    drop(step(&["read-tree", "HEAD"]));
    let tree = step(&["add", "-A", "--", "."])
        .and_then(|_| step(&["write-tree"]))
        .map(|tick| tick.trim().to_owned())
        .filter(|tick| !tick.is_empty());
    drop(std::fs::remove_dir_all(&tmp));

    tree
}

/// `resolveRef`: the commit `reference` names in `dir`.
pub(super) fn resolve_ref(dir: &Path, reference: &str) -> Option<String> {
    let mut cmd = git_in(dir);
    cmd.args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("{reference}^{{commit}}"));

    run_bounded(cmd, GIT_QUERY_TIMEOUT_MS, 1024 * 1024)
        .map(|string| string.trim().to_owned())
        .filter(|string| !string.is_empty())
}

/// The real `git ls-files` and file reads of a worktree.
pub(super) struct GitWorktree;

impl Worktree for GitWorktree {
    fn ls_files(&self, dir: &str) -> Option<String> {
        let mut cmd = Command::new("git");
        cmd.args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(dir);

        run_bounded(cmd, GIT_QUERY_TIMEOUT_MS, LS_FILES_MAX_BYTES)
    }

    fn read(&self, dir: &str, path: &str) -> Option<Vec<u8>> {
        std::fs::read(Path::new(dir).join(path)).ok()
    }
}
