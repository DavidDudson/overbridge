//! The meta folder every process shares (`metaDir()` in `src/paths.ts`).

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::FsError;

/// `<root>/.overbridge`: state, lock, agent files and the history all live under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaDir(PathBuf);

impl MetaDir {
    /// The meta folder of `root`.
    ///
    /// # Errors
    ///
    /// None today; it keeps the `Result` its callers already handle.
    pub fn open(root: &Path) -> Result<Self, FsError> {
        Ok(Self(root.join(".overbridge")))
    }

    /// `state.json`.
    #[must_use]
    pub fn state_file(&self) -> PathBuf {
        self.0.join("state.json")
    }

    /// `state.lock`, the lock `state_file` is updated under.
    #[must_use]
    pub fn state_lock(&self) -> PathBuf {
        self.0.join("state.lock")
    }

    /// `agent/`: one `<ws>.json` per workspace.
    #[must_use]
    pub fn agent_dir(&self) -> PathBuf {
        self.0.join("agent")
    }

    /// `history/`: one jsonl per workspace.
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

/// The workspaces root: `OVERBRIDGE_ROOT` (as the caller read it) or `<home>/workspaces`, with symlinks resolved
/// once it exists, as `root()` does.
pub fn resolve_root(env_root: Option<&OsStr>, home: &Path) -> PathBuf {
    let dir = env_root.map_or_else(|| home.join("workspaces"), PathBuf::from);
    let absolute = std::path::absolute(&dir).unwrap_or(dir);
    fs::canonicalize(&absolute).unwrap_or(absolute)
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
}
