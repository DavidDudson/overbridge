//! What the guard reads about the world it runs in: variable lookups, the workspaces root, which workspace a folder is in,
//! whether it is a review environment, whether a tool server runs, and which repos it holds.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::paths::resolve;

/// Variable lookups, so a test needs no process environment.
pub trait Vars {
    fn get(&self, key: &str) -> Option<String>;
}

impl<F: Fn(&str) -> Option<String>> Vars for F {
    fn get(&self, key: &str) -> Option<String> {
        self(key)
    }
}

/// How one comparison ended.

/// The workspaces root: `OVERBRIDGE_ROOT` or `~/workspaces`, symlinks resolved when it exists.
pub(crate) fn root_of(vars: &dyn Vars, home: &Path) -> PathBuf {
    let dir = vars
        .get("OVERBRIDGE_ROOT")
        .map_or_else(|| home.join("workspaces"), PathBuf::from);
    let dir = resolve(&std::env::current_dir().unwrap_or_default(), &dir);

    std::fs::canonicalize(&dir).unwrap_or(dir)
}

/// `workspaceOf`: the first folder of `dir` under `root`, unless it is hidden.
pub(crate) fn workspace_of(root: &Path, dir: &Path) -> Option<String> {
    let rel = resolve(Path::new("/"), dir)
        .strip_prefix(root)
        .ok()?
        .to_path_buf();
    let first = rel.components().next()?.as_os_str().to_str()?.to_owned();

    (!first.starts_with('.')).then_some(first)
}

/// Whether `ws` is a review environment: its state entry has a `review` key. A state file that cannot be used counts as
/// one for a workspace named like one, so the guard fails closed where it matters.
pub(crate) fn is_review(meta: &Path, ws: &str) -> bool {
    let by_name = ws.starts_with("review-");
    let text = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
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
        .is_some_and(|w| w.contains_key("review"))
}

/// Whether session `key` has a tool server running (`mcpLoaded`): its `.mcp` marker names a live process. Without `/proc` a marker is
/// taken as live.
pub(crate) fn mcp_loaded(meta: &Path, key: &str) -> bool {
    let pid = std::fs::read_to_string(meta.join("agent").join(format!("{key}.mcp")))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("pid").and_then(Value::as_u64));
    let proc = Path::new("/proc");

    pid.is_some_and(|pid| !proc.exists() || proc.join(pid.to_string()).exists())
}

/// The repos `ws` holds (`reposOf`): the keys of its state entry's `repos`; `None` when the state cannot be read.
pub(crate) fn repos_of(meta: &Path, ws: &str) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(meta.join("state.json")).ok()?;
    let state: Value = serde_json::from_str(&text).ok()?;

    Some(
        state
            .get("workspaces")?
            .get(ws)
            .and_then(|w| w.get("repos"))
            .and_then(Value::as_object)
            .map_or_else(Vec::new, |repos| repos.keys().cloned().collect()),
    )
}

/// Decide `payload` as the Rust guard would and compare it with `reported`.
///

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
