//! Path handling as `src/paths.ts` does it for the guard: lexical `resolve`, symlink-resolving `real_path`, `isInside`.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// What [`real_path`] returns for a path it cannot resolve: inside no folder, so no containment check passes it.
pub(crate) const UNRESOLVABLE: &str = "/dev/null/unresolvable";

/// `p` made absolute against `base` and normalised without touching the disk, as `path.resolve` does.
#[must_use]
pub fn resolve(base: &Path, path: &Path) -> PathBuf {
    let joined = base.join(path);
    let joined = if joined.is_absolute() {
        joined
    } else {
        std::env::current_dir().unwrap_or_default().join(joined)
    };
    let mut out = PathBuf::new();

    for ch in joined.components() {
        match ch {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other @ (Component::Prefix(_) | Component::RootDir | Component::Normal(_)) => {
                out.push(other);
            }
        }
    }

    out
}

/// `path.join`: the parts glued with one separator and normalised, a leading slash on a later part not replacing the start.
#[must_use]
pub fn join(base: &Path, parts: &[&str]) -> PathBuf {
    let mut out = base.to_path_buf();

    for part in parts {
        out.push(part.trim_start_matches('/'));
    }

    resolve(Path::new("/"), &out)
}

/// `p` with every symlink resolved, for a path that may not exist yet.
///
/// The deepest existing ancestor is resolved and the
/// missing tail put back. A dangling symlink on the way is `UNRESOLVABLE`, since where a write through it lands is unknown.
#[must_use]
pub fn real_path(path: &Path) -> PathBuf {
    let mut tail: Vec<OsString> = Vec::new();
    let mut cur = path.to_path_buf();

    loop {
        if let Ok(real) = std::fs::canonicalize(&cur) {
            return tail.iter().rev().fold(real, |acc, part| acc.join(part));
        }

        if std::fs::symlink_metadata(&cur).is_ok_and(|found| found.file_type().is_symlink()) {
            return PathBuf::from(UNRESOLVABLE);
        }

        let (Some(parent), Some(name)) = (cur.parent(), cur.file_name()) else {
            return PathBuf::from(UNRESOLVABLE);
        };

        tail.push(name.to_owned());
        cur = parent.to_path_buf();
    }
}

/// Whether `child` is `parent` or under it. Like the TypeScript check, a first step that merely starts with `..` counts as outside.
#[must_use]
pub fn is_inside(child: &Path, parent: &Path) -> bool {
    let (child, parent) = (
        resolve(Path::new("/"), child),
        resolve(Path::new("/"), parent),
    );
    let mut child = child.components();

    for want in parent.components() {
        if child.next() != Some(want) {
            return false;
        }
    }

    child
        .next()
        .is_none_or(|first| !first.as_os_str().to_string_lossy().starts_with(".."))
}

/// `p` as the guard reads it: `~` and `~/` mean `home`, a relative path means `dir`, symlinks resolved.
#[must_use]
pub fn expand_in(home: &Path, dir: &Path, path: &str) -> PathBuf {
    real_path(&named_in(home, dir, path))
}

/// `p` as the caller wrote it, `~` expanded and made absolute, symlinks left alone. What a block message shows, so it reads the
/// same on every platform (macOS resolves `/tmp` to `/private/tmp`).
#[must_use]
pub fn named_in(home: &Path, dir: &Path, part: &str) -> PathBuf {
    let path = match part.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => join(home, &[rest]),
        _ => PathBuf::from(part),
    };

    resolve(dir, &path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case("/w/ws1", "/w/ws1", true)]
    #[case("/w/ws1/app/x.ts", "/w/ws1", true)]
    #[case("/w/ws10/app", "/w/ws1", false)]
    #[case("/w/ws1/../ws2", "/w/ws1", false)]
    #[case("/w/ws1/..x/y", "/w/ws1", false)]
    #[case("/w", "/w/ws1", false)]
    #[case("/w/ws1/a/", "/w/ws1/", true)]
    fn inside(#[case] child: &str, #[case] parent: &str, #[case] want: bool) {
        assert_eq!(is_inside(Path::new(child), Path::new(parent)), want);
    }

    #[rstest]
    #[case("/w/ws1/app", "../x", "/w/ws1/x")]
    #[case("/w/ws1/app", "/a//b/./c", "/a/b/c")]
    #[case("/w/ws1/app", "", "/w/ws1/app")]
    #[case("/", "../..", "/")]
    fn resolves(#[case] base: &str, #[case] path: &str, #[case] want: &str) {
        assert_eq!(
            resolve(Path::new(base), Path::new(path)),
            PathBuf::from(want)
        );
    }

    #[rstest]
    #[case("~", "/h")]
    #[case("~/x/y", "/h/x/y")]
    #[case("~//x", "/h/x")]
    #[case("~other/x", "/w/ws1/app/~other/x")]
    #[case("rel/p", "/w/ws1/app/rel/p")]
    fn expands(#[case] path: &str, #[case] want: &str) {
        let got = expand_in(Path::new("/h"), Path::new("/w/ws1/app"), path);

        assert_eq!(got, PathBuf::from(want));
    }

    #[test]
    fn a_missing_tail_is_kept_and_a_symlink_resolved() {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(base.join("real")).unwrap();
        std::os::unix::fs::symlink(base.join("real"), base.join("link")).unwrap();

        assert_eq!(
            real_path(&base.join("link/new/file")),
            base.join("real/new/file")
        );
    }

    #[test]
    fn a_named_path_keeps_its_symlinks_and_expands_home() {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(base.join("real")).unwrap();
        std::os::unix::fs::symlink(base.join("real"), base.join("link")).unwrap();

        assert_eq!(
            named_in(Path::new("/h"), &base, "link/x"),
            base.join("link/x")
        );
        assert_eq!(
            named_in(Path::new("/h"), &base, "~/a/../b"),
            PathBuf::from("/h/b")
        );
    }

    #[test]
    fn a_dangling_symlink_is_unresolvable() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/nonexistent/target", dir.path().join("dangling")).unwrap();

        assert_eq!(
            real_path(&dir.path().join("dangling/x")),
            PathBuf::from(UNRESOLVABLE)
        );
    }
}
