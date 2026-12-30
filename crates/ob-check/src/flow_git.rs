//! The `git` calls behind a check's reuse stamp: bounded child runs, the worktree tree object, ref resolution and the worktree listing.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ob_checkq::pass::Worktree;

/// How long a `git` call that stamps a tree may run.
const GIT_TIMEOUT_MS: u64 = 10_000;
/// How long a `git` call that reads the repo may run (the default `git` timeout).
const GIT_QUERY_TIMEOUT_MS: u64 = 30_000;
/// The largest `git ls-files` listing read.
const LS_FILES_MAX_BYTES: usize = 256 * 1024 * 1024;

/// The output of a bounded `git` (or other) call, or none when it fails, runs over `timeout_ms` or prints over `max_bytes`.
pub(crate) fn run_bounded(mut cmd: Command, timeout_ms: u64, max_bytes: usize) -> Option<String> {
    let limit = Duration::from_millis(timeout_ms);
    ob_meter::count_spawn(cmd.get_program(), cmd.get_args());
    let output = ob_spawn::output_capped(&mut cmd, limit, max_bytes).ok()?;

    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

pub(crate) fn git_in(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir);

    cmd
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// The tree object of the worktree as it is now, tracked and untracked files, built in a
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

/// The commit `reference` names in `dir`.
pub(super) fn resolve_ref(dir: &Path, reference: &str) -> Option<String> {
    let mut cmd = git_in(dir);
    cmd.args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("{reference}^{{commit}}"));

    run_bounded(cmd, GIT_QUERY_TIMEOUT_MS, 1024 * 1024)
        .map(|string| string.trim().to_owned())
        .filter(|string| !string.is_empty())
}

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

    fn is_dir(&self, dir: &str, path: &str) -> bool {
        Path::new(dir).join(path).is_dir()
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::time::{Duration, Instant};

    use super::run_bounded;

    #[test]
    fn a_grandchild_holding_stdout_does_not_outlast_the_limit() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 20 2>/dev/null & echo out"]);
        let start = Instant::now();

        let got = run_bounded(command, 500, 1024);

        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(got, None);
    }
}
