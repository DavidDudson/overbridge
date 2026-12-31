//! What the guard reads about the world it runs in.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::paths::resolve;

/// Lets a test run without the process environment.
pub trait Vars {
    fn get(&self, key: &str) -> Option<String>;
}

impl<Func: Fn(&str) -> Option<String>> Vars for Func {
    fn get(&self, key: &str) -> Option<String> {
        self(key)
    }
}

/// `OVERBRIDGE_ROOT` or `~/workspaces`, symlinks resolved when it exists.
pub(crate) fn root_of(vars: &dyn Vars, home: &Path) -> PathBuf {
    ob_fs::resolve_root(vars.get("OVERBRIDGE_ROOT").as_deref().map(OsStr::new), home)
}

/// Hidden folders are no workspace.
pub(crate) fn workspace_of(root: &Path, dir: &Path) -> Option<String> {
    let rel = resolve(Path::new("/"), dir)
        .strip_prefix(root)
        .ok()?
        .to_path_buf();
    let first = rel.components().next()?.as_os_str().to_str()?.to_owned();

    (!first.starts_with('.')).then_some(first)
}

/// The workspace was started with `--local-dir`. Unreadable state counts as not.
pub(crate) fn is_local_dir(meta: &Path, ws: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(meta.join("state.json")) else {
        return false;
    };
    let Ok(state) = serde_json::from_str::<Value>(&text) else {
        return false;
    };

    state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .and_then(|record| record.get("localDir"))
        .and_then(Value::as_bool)
        == Some(true)
}

/// A state entry with a `review` key.
///
/// An unusable state file counts as one for a workspace named like one, so the guard fails closed where it matters.
pub(crate) fn is_review(meta: &Path, ws: &str) -> bool {
    let by_name = ws.starts_with("review-");
    let text = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(tail) => tail,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return by_name,
    };
    let Ok(Value::Object(state)) = serde_json::from_str::<Value>(&text) else {
        return by_name;
    };
    let Some(Value::Object(workspaces)) = state.get("workspaces") else {
        return by_name;
    };

    workspaces
        .get(ws)
        .and_then(Value::as_object)
        .is_some_and(|word| word.contains_key("review"))
}

/// The `.mcp` marker of `key` names a live process.
pub(crate) fn mcp_loaded(meta: &Path, key: &str) -> bool {
    let pid = std::fs::read_to_string(meta.join("agent").join(format!("{key}.mcp")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("pid").and_then(Value::as_u64));

    pid.and_then(|pid| u32::try_from(pid).ok())
        .is_some_and(ob_fs::liveness::pid_alive)
}

/// `None` when the state cannot be read.
pub(crate) fn repos_of(meta: &Path, ws: &str) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(meta.join("state.json")).ok()?;
    let state: Value = serde_json::from_str(&text).ok()?;

    Some(
        state
            .get("workspaces")?
            .get(ws)
            .and_then(|word| word.get("repos"))
            .and_then(Value::as_object)
            .map_or_else(Vec::new, |repos| repos.keys().cloned().collect()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();

        std::fs::create_dir_all(root.join("ws1")).unwrap();

        (dir, root)
    }

    #[test]
    fn a_review_workspace_is_read_from_the_state_file() {
        let (_dir, root) = root();
        std::fs::create_dir_all(root.join(".overbridge")).unwrap();
        let meta = root.join(".overbridge");

        assert!(!is_review(&meta, "ws1"), "no state file");

        std::fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{"ws1":{"review":{}},"ws2":{}}}"#,
        )
        .unwrap();
        assert_eq!(
            (is_review(&meta, "ws1"), is_review(&meta, "ws2")),
            (true, false)
        );

        std::fs::write(meta.join("state.json"), "{broken").unwrap();
        assert_eq!(
            (is_review(&meta, "review-x"), is_review(&meta, "ws1")),
            (true, false)
        );
    }

    #[test]
    fn the_workspace_comes_from_the_folder() {
        let (_dir, root) = root();

        assert_eq!(
            workspace_of(&root, &root.join("ws1/app")),
            Some("ws1".to_owned())
        );
        assert_eq!(workspace_of(&root, &root.join(".overbridge/x")), None);
        assert_eq!(workspace_of(&root, Path::new("/elsewhere")), None);
    }
}
