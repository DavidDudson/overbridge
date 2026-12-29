use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::FsError;

/// `<root>/.overbridge`: state, lock, agent files and history live under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaDir(PathBuf);

impl MetaDir {
    /// # Errors
    /// Never fails; the `Result` is what callers handle.
    pub fn open(root: &Path) -> Result<Self, FsError> {
        Ok(Self(root.join(".overbridge")))
    }

    #[must_use]
    pub fn state_file(&self) -> PathBuf {
        self.0.join("state.json")
    }

    #[must_use]
    pub fn state_lock(&self) -> PathBuf {
        self.0.join("state.lock")
    }

    /// One `<ws>.json` per workspace.
    #[must_use]
    pub fn agent_dir(&self) -> PathBuf {
        self.0.join("agent")
    }

    /// One jsonl per workspace.
    #[must_use]
    pub fn history_dir(&self) -> PathBuf {
        self.0.join("history")
    }
}

impl AsRef<Path> for MetaDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

/// `OVERBRIDGE_ROOT` or `<home>/workspaces`, with symlinks resolved once it exists. An empty value is unset.
pub fn resolve_root(env_root: Option<&OsStr>, home: &Path) -> PathBuf {
    let dir = env_root
        .filter(|root| !root.is_empty())
        .map_or_else(|| home.join("workspaces"), PathBuf::from);
    let absolute = std::path::absolute(&dir).unwrap_or(dir);
    fs::canonicalize(&absolute).unwrap_or(absolute)
}

/// [`resolve_root`] for a caller whose `HOME` may be unset: `None` when neither variable names a root.
#[must_use]
pub fn find_root(env_root: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    let env_root = env_root.filter(|root| !root.is_empty());

    (env_root.is_some() || home.is_some())
        .then(|| resolve_root(env_root, Path::new(home.unwrap_or_default())))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn paths_are_under_dot_overbridge() {
        let tmp = tempfile::tempdir().unwrap();
        let meta = MetaDir::open(tmp.path()).unwrap();
        let root = tmp.path().join(".overbridge");
        assert_eq!(meta.as_ref(), root);
        assert_eq!(meta.state_file(), root.join("state.json"));
        assert_eq!(meta.state_lock(), root.join("state.lock"));
        assert_eq!(meta.agent_dir(), root.join("agent"));
        assert_eq!(meta.history_dir(), root.join("history"));
    }

    #[test]
    fn the_root_is_the_env_value_or_workspaces_under_home() {
        let tmp = tempfile::tempdir().unwrap();
        let real = fs::canonicalize(tmp.path()).unwrap();
        assert_eq!(resolve_root(Some(real.as_os_str()), Path::new("/h")), real);
        assert_eq!(
            resolve_root(None, Path::new("/no/such/home")),
            Path::new("/no/such/home/workspaces")
        );
        let link = real.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(resolve_root(Some(link.as_os_str()), Path::new("/h")), real);
    }

    #[test]
    fn an_empty_or_unset_root_is_workspaces_under_home() {
        for (env_root, home, resolved, found) in [
            (Some("/r"), Some("/h"), "/r", Some("/r")),
            (Some("/r"), None, "/r", Some("/r")),
            (Some(""), Some("/h"), "/h/workspaces", Some("/h/workspaces")),
            (None, Some("/h"), "/h/workspaces", Some("/h/workspaces")),
        ] {
            let env_root = env_root.map(OsStr::new);
            let under = Path::new(home.unwrap_or_default());

            assert_eq!(
                resolve_root(env_root, under),
                Path::new(resolved),
                "{env_root:?} {home:?}"
            );
            assert_eq!(
                find_root(env_root, home.map(OsStr::new)),
                found.map(PathBuf::from),
                "{env_root:?} {home:?}"
            );
        }
        assert_eq!(find_root(None, None), None);
        assert_eq!(find_root(Some(OsStr::new("")), None), None);
    }
}
