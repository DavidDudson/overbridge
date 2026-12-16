//! The meta folder every process shares (`metaDir()` in `src/paths.ts`).

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::FsError;

/// `<root>/.overbridge`: state, lock, agent files and the history all live under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaDir(PathBuf);

impl MetaDir {
    /// The meta folder of `root`, first renaming the pre-rename `.ws` folder in place if only that exists.
    ///
    /// # Errors
    ///
    /// [`FsError::Io`] when the legacy folder cannot be renamed.
    pub fn open(root: &Path) -> Result<Self, FsError> {
        let dir = root.join(".overbridge");
        let legacy = root.join(".ws");
        if !dir.exists()
            && legacy.exists()
            && let Err(err) = fs::rename(&legacy, &dir)
            && !dir.exists()
        {
            return Err(FsError::io(&legacy)(err));
        }
        Ok(Self(dir))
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
    fn a_legacy_ws_folder_is_renamed_once() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join(".ws")).unwrap();
        fs::write(tmp.path().join(".ws").join("state.json"), "{}").unwrap();
        let meta = MetaDir::open(tmp.path()).unwrap();
        assert_eq!(fs::read_to_string(meta.state_file()).unwrap(), "{}");
        assert!(!tmp.path().join(".ws").exists(), "legacy folder moved");
    }

    #[test]
    fn an_existing_meta_folder_wins_over_a_legacy_one() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join(".ws")).unwrap();
        fs::create_dir_all(tmp.path().join(".overbridge")).unwrap();
        MetaDir::open(tmp.path()).unwrap();
        assert!(tmp.path().join(".ws").exists(), "legacy folder untouched");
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
