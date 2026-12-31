//! What a repository's own files say, read without starting git. `None` means ask git.

use std::fs;
use std::path::{Path, PathBuf};

/// The git folder of the checkout at `wt`: `.git`, or what a linked worktree's `.git` file names.
fn git_dir(wt: &Path) -> Option<PathBuf> {
    let dot = wt.join(".git");

    if dot.is_dir() {
        return Some(dot);
    }
    let text = fs::read_to_string(&dot).ok()?;
    let named = text.strip_prefix("gitdir:")?.trim();

    Some(wt.join(named))
}

/// The index of the checkout at `wt`. `None` under `GIT_INDEX_FILE`, which only git resolves.
#[must_use]
pub fn git_index_path(wt: &Path) -> Option<PathBuf> {
    if std::env::var_os("GIT_INDEX_FILE").is_some() {
        return None;
    }

    git_dir(wt)
        .map(|dir| dir.join("index"))
        .filter(|index| index.is_file())
}

/// The branch the bare repository `bare` has checked out; `None` when detached or kept in a reftable.
#[must_use]
pub fn bare_head_branch(bare: &Path) -> Option<String> {
    let head = fs::read_to_string(bare.join("HEAD")).ok()?;

    head.strip_prefix("ref: refs/heads/")
        .map(str::trim_end)
        .filter(|branch| !branch.is_empty() && *branch != ".invalid")
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::branch("ref: refs/heads/feat/x\n", Some("feat/x"))]
    #[case::detached("0123abc\n", None)]
    #[case::reftable("ref: refs/heads/.invalid\n", None)]
    fn a_bare_head_names_its_branch(#[case] head: &str, #[case] want: Option<&str>) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("HEAD"), head).unwrap();

        assert_eq!(bare_head_branch(dir.path()).as_deref(), want);
    }

    #[rstest]
    #[case::own_folder(".git/index", None, ".git/index")]
    #[case::linked("store/wt/index", Some("gitdir: store/wt\n"), "store/wt/index")]
    fn the_index_is_found_in_the_git_folder(
        #[case] index: &str,
        #[case] pointer: Option<&str>,
        #[case] want: &str,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(index);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "").unwrap();

        if let Some(pointer) = pointer {
            fs::write(dir.path().join(".git"), pointer).unwrap();
        }

        assert_eq!(git_index_path(dir.path()), Some(dir.path().join(want)));
    }
}
