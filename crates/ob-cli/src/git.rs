//! The git reads `status` needs, behind a trait so tests inject a fake and the process boundary stays in one place.
//!
//! HEAD is read in-process through `ob-git` (gix); the changed files spawn `git status`, which ob-git has no gix read for.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use ob_git::GitRead as _;

/// Most paths `changed` lists: a worktree with thousands of changes names the first of them.
pub const CHANGED_MAX: usize = 50;

/// How long one git call may run before it is killed and read as failed.
const LIMIT: Duration = Duration::from_secs(10);

/// What `status` reads from a worktree. `Sync`: `status` reads the worktrees on several threads.
pub trait Git: Sync {
    /// The branch HEAD is on, else `detached@<short sha>`; `(missing)` when the folder is gone.
    fn head(&self, wt: &Path) -> String;
    /// `git status --porcelain` lines, at most [`CHANGED_MAX`]; none when the folder is gone or git fails.
    fn changed(&self, wt: &Path) -> Vec<String>;
    /// The top folder of the repository holding `cwd`.
    fn toplevel(&self, cwd: &Path) -> Option<PathBuf>;
    /// `git symbolic-ref --short HEAD` in a bare repo: its default branch.
    fn symbolic_head(&self, _bare: &Path) -> Option<String> {
        None
    }
    /// `git show <spec>` in a repo: the file's text, none when git fails.
    fn show(&self, _repo: &Path, _spec: &str) -> Option<String> {
        None
    }
}

/// `ob-git` for HEAD (in-process), the `git` binary for the rest, every spawn time-limited.
#[derive(Debug, Clone, Copy, Default)]
pub struct GitCli;

impl Git for GitCli {
    fn head(&self, wt: &Path) -> String {
        ob_git::Git::default().head(wt)
    }

    fn changed(&self, wt: &Path) -> Vec<String> {
        if !wt.exists() {
            return Vec::new();
        }

        run(wt, &["status", "--porcelain", "--branch", "-z"])
            .map_or_else(Vec::new, |out| changed_lines(&out))
    }

    fn toplevel(&self, cwd: &Path) -> Option<PathBuf> {
        run(cwd, &["rev-parse", "--show-toplevel"])
            .filter(|item| !item.is_empty())
            .map(PathBuf::from)
    }

    fn symbolic_head(&self, bare: &Path) -> Option<String> {
        run(bare, &["symbolic-ref", "--short", "HEAD"]).filter(|byte| !byte.is_empty())
    }

    fn show(&self, repo: &Path, spec: &str) -> Option<String> {
        run(repo, &["show", spec])
    }
}

/// The records of `git status --porcelain --branch -z` after the branch header, a rename or copy's source folded into it.
#[must_use]
pub fn changed_lines(out: &str) -> Vec<String> {
    let mut records = out.split('\0').skip(1);
    let mut changed = Vec::new();

    while changed.len() < CHANGED_MAX {
        let Some(rec) = records.next() else { break };
        if rec.is_empty() {
            continue;
        }
        changed.push(rec.to_owned());
        let mut chars = rec.chars();
        let first = chars.next();
        let second = chars.next();
        // a rename or copy is followed by its source path as a record of its own
        if matches!(first, Some('R' | 'C')) || matches!(second, Some('R' | 'C')) {
            records.next();
        }
    }

    changed
}

/// `git -C <dir> <args>`: trimmed stdout when it exits 0 inside the limit, else None.
fn run(dir: &Path, args: &[&str]) -> Option<String> {
    ob_meter::count_spawn("git");
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let read = stdout.read_to_end(&mut buf).is_ok();
        match tx.send((read, buf)) {
            Ok(()) | Err(_) => {}
        }
    });

    let Ok((read, buf)) = rx.recv_timeout(LIMIT) else {
        match child.kill() {
            Ok(()) | Err(_) => {}
        }
        match child.wait() {
            Ok(_) | Err(_) => {}
        }
        return None;
    };
    let status = child.wait().ok()?;

    (status.success() && read).then(|| String::from_utf8_lossy(&buf).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn header_is_dropped_and_a_rename_swallows_its_source() {
        let out = "## main...origin/main\0 M a.rs\0R  new.rs\0old.rs\0?? b.rs\0";

        assert_eq!(changed_lines(out), vec![" M a.rs", "R  new.rs", "?? b.rs"]);
    }

    #[test]
    fn a_worktree_rename_in_the_second_column_swallows_its_source_too() {
        assert_eq!(
            changed_lines("## x\0 R new\0old\0 M z\0"),
            vec![" R new", " M z"]
        );
    }

    #[test]
    fn the_list_stops_at_the_cap() {
        let body: String = (0..60)
            .map(|index| ["?? f", &index.to_string(), "\0"].concat())
            .collect();
        let lines = changed_lines(&format!("## x\0{body}"));

        assert_eq!(
            (lines.len(), lines.last().map(String::as_str)),
            (CHANGED_MAX, Some("?? f49"))
        );
    }
}
