//! HEAD of a worktree read from its git files, with no process: the twin of `readHeadSha` in `src/cleanup-mark.ts`.

use std::fs;
use std::path::{Path, PathBuf};

/// A commit id: 40 to 64 lower-case hex digits.
fn is_sha(text: &str) -> bool {
    (40..=64).contains(&text.len())
        && text
            .chars()
            .all(|digit| matches!(digit, '0'..='9' | 'a'..='f'))
}

/// `target` against `base`, as `path.resolve` joins them.
fn resolve(base: &Path, target: &str) -> PathBuf {
    base.join(target)
}

/// HEAD's commit id of the worktree at `worktree`: a detached HEAD holds the id, an attached one a ref (loose, else
/// packed). None when anything is unreadable, which reads as stale.
pub(crate) fn read_head_sha(worktree: &Path) -> Option<String> {
    let pointer = fs::read_to_string(worktree.join(".git")).ok()?;
    let gitdir = resolve(
        worktree,
        pointer.strip_prefix("gitdir:").unwrap_or(&pointer).trim(),
    );
    let head = fs::read_to_string(gitdir.join("HEAD")).ok()?;
    let head = head.trim();

    if is_sha(head) {
        return Some(head.to_owned());
    }
    let reference = head.strip_prefix("ref: ").filter(|name| !name.is_empty())?;
    let common = match fs::read_to_string(gitdir.join("commondir")) {
        Ok(text) => resolve(&gitdir, text.trim()),
        Err(_) => gitdir,
    };
    let loose = common.join(reference);

    if loose.exists() {
        let sha = fs::read_to_string(&loose).ok()?;
        return Some(sha.trim().to_owned()).filter(|text| is_sha(text));
    }
    let packed = fs::read_to_string(common.join("packed-refs")).ok()?;
    let line = packed.lines().find(|line| {
        line.strip_suffix(reference)
            .is_some_and(|front| front.ends_with(' '))
    })?;
    let sha = line.split(' ').next()?;

    Some(sha.to_owned()).filter(|text| is_sha(text))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    fn tree(head: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("git")).unwrap();
        fs::write(dir.path().join(".git"), "gitdir: git\n").unwrap();
        fs::write(dir.path().join("git/HEAD"), head).unwrap();
        dir
    }

    #[test]
    fn a_detached_head_is_its_id() {
        let dir = tree(&format!("{SHA}\n"));
        assert_eq!(read_head_sha(dir.path()), Some(SHA.to_owned()));
    }

    #[test]
    fn an_attached_head_reads_the_loose_ref_then_the_packed_one() {
        let dir = tree("ref: refs/heads/main\n");
        assert_eq!(read_head_sha(dir.path()), None);
        fs::write(
            dir.path().join("git/packed-refs"),
            format!("# pack\n{SHA} refs/heads/main\n"),
        )
        .unwrap();
        assert_eq!(read_head_sha(dir.path()), Some(SHA.to_owned()));
        let other = "f".repeat(40);
        fs::create_dir_all(dir.path().join("git/refs/heads")).unwrap();
        fs::write(dir.path().join("git/refs/heads/main"), format!("{other}\n")).unwrap();
        assert_eq!(read_head_sha(dir.path()), Some(other));
    }

    #[test]
    fn a_main_checkout_or_a_bad_id_reads_as_unknown() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        assert_eq!(read_head_sha(dir.path()), None);
        let bad = tree("ABCDEF\n");
        assert_eq!(read_head_sha(bad.path()), None);
    }
}
