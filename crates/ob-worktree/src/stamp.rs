//! What says a worktree may have moved, read from the file system alone: no child process.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A file's write time and size; `None` when there is no such file.
#[must_use]
pub fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The stamps of the git files of every repo folder in `ws_dir`: a stage, a commit, a checkout and [`mark_patched`] each
/// change one. Any other edit to a worktree file changes none.
#[must_use]
pub fn git_stamp(ws_dir: &Path) -> Vec<(PathBuf, Option<(SystemTime, u64)>)> {
    let Ok(entries) = std::fs::read_dir(ws_dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .flat_map(|entry| git_files(&entry.path()))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|file| {
            let stamp = file_stamp(&file);
            (file, stamp)
        })
        .collect()
}

/// The file in a repo's git folder that says overbridge wrote its worktree.
const PATCHED: &str = "overbridge-patched";

/// Moves the stamp after a write that no git file shows, such as a reverted hunk.
pub(crate) fn mark_patched(repo: &Path) -> std::io::Result<()> {
    std::fs::write(git_dir(repo).join(PATCHED), "")
}

/// A linked worktree's `.git` is a file that names its folder.
fn git_dir(repo: &Path) -> PathBuf {
    let dot = repo.join(".git");
    std::fs::read_to_string(&dot)
        .ok()
        .and_then(|text| Some(repo.join(text.strip_prefix("gitdir:")?.trim())))
        .unwrap_or(dot)
}

fn git_files(repo: &Path) -> Vec<PathBuf> {
    if !repo.join(".git").exists() {
        return Vec::new();
    }
    let dir = git_dir(repo);
    // `commondir` names the folder a linked worktree shares.
    let common = std::fs::read_to_string(dir.join("commondir"))
        .map_or_else(|_| dir.clone(), |text| dir.join(text.trim()));
    let head = dir.join("HEAD");
    let branch = std::fs::read_to_string(&head)
        .ok()
        .and_then(|text| Some(common.join(text.strip_prefix("ref:")?.trim())));
    [
        dir.join("index"),
        head,
        common.join("packed-refs"),
        dir.join(PATCHED),
    ]
    .into_iter()
    .chain(branch)
    .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rstest::rstest;

    use super::*;
    use crate::runner::{Git as _, SystemGit};

    #[test]
    fn a_marked_patch_moves_the_stamp() {
        let ws = tempfile::tempdir().expect("tempdir");
        let repo = ws.path().join("r");
        std::fs::create_dir_all(repo.join(".git")).expect("git dir");
        let before = git_stamp(ws.path());

        mark_patched(&repo).expect("mark");

        assert_ne!(git_stamp(ws.path()), before);
    }

    #[rstest]
    #[case::a_stage(&["add", "a.txt"])]
    #[case::a_commit(&["commit", "-q", "-a", "-m", "next"])]
    #[case::a_checkout(&["checkout", "-q", "-b", "other"])]
    fn a_git_write_in_a_linked_worktree_moves_the_stamp(#[case] write: &[&str]) {
        let root = tempfile::tempdir().expect("tempdir");
        let main = root.path().join("main");
        let ws = root.path().join("w");
        std::fs::create_dir_all(&main).expect("repo dir");
        let git = |dir: &Path, args: &[&str]| {
            let config = [
                "-c",
                "user.email=t@example.com",
                "-c",
                "user.name=t",
                "-c",
                "commit.gpgsign=false",
            ];
            let line: Vec<&str> = config.iter().chain(args).copied().collect();
            SystemGit::new(Duration::from_secs(10))
                .run(dir, &line, "")
                .expect("git");
        };
        git(&main, &["init", "-q"]);
        std::fs::write(main.join("a.txt"), "one\n").expect("write");
        git(&main, &["add", "a.txt"]);
        git(&main, &["commit", "-q", "-m", "first"]);
        git(&main, &["worktree", "add", "-q", "-b", "side", "../w/r"]);
        std::fs::write(ws.join("r").join("a.txt"), "one\ntwo\n").expect("edit");
        let before = git_stamp(&ws);

        git(&ws.join("r"), write);

        assert_ne!(git_stamp(&ws), before);
    }
}
