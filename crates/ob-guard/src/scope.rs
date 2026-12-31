//! What the guard reads about the world it runs in.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use ob_proto::state_view::{self, StateError, Workspaces};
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

/// What `<meta>/state.json` says of one workspace.
pub(crate) struct Facts {
    /// Started with `--local-dir`.
    pub local_dir: bool,
    /// A state entry with a `review` key.
    pub review: bool,
    /// The claimed repos; `None` when there is no state to read them from.
    pub repos: Option<Vec<String>>,
    /// Why the state could not be read. The other fields then grant nothing.
    pub fault: Option<StateError>,
}

/// An unusable state file counts as a review for a workspace named like one, so the guard fails closed where it matters.
pub(crate) fn facts(meta: &Path, ws: &str) -> Facts {
    read_facts(meta, ws).unwrap_or_else(|fault| Facts {
        local_dir: false,
        review: ws.starts_with("review-"),
        repos: None,
        fault: Some(fault),
    })
}

fn read_facts(meta: &Path, ws: &str) -> Result<Facts, StateError> {
    let none = |repos| Facts {
        local_dir: false,
        review: false,
        repos,
        fault: None,
    };
    let Some(state) = state_view::read(std::fs::read_to_string(meta.join("state.json")))? else {
        return Ok(none(None));
    };
    let Some(record) = Workspaces::of(&state)?.record(ws)? else {
        return Ok(none(Some(Vec::new())));
    };
    let fault = record.claims().err();

    Ok(Facts {
        local_dir: fault.is_none()
            && record.fields().get("localDir").and_then(Value::as_bool) == Some(true),
        review: record.has("review"),
        repos: record
            .repo_names()
            .map(|names| names.into_iter().map(str::to_owned).collect()),
        fault,
    })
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

        assert!(!facts(&meta, "ws1").review, "no state file");

        std::fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{"ws1":{"review":{}},"ws2":{}}}"#,
        )
        .unwrap();
        assert_eq!(
            (facts(&meta, "ws1").review, facts(&meta, "ws2").review),
            (true, false)
        );

        std::fs::write(meta.join("state.json"), "{broken").unwrap();
        assert_eq!(
            (facts(&meta, "review-x").review, facts(&meta, "ws1").review),
            (true, false)
        );
    }

    #[test]
    fn a_damaged_record_is_reported_and_grants_nothing() {
        let (_dir, root) = root();
        std::fs::create_dir_all(root.join(".overbridge")).unwrap();
        let meta = root.join(".overbridge");
        std::fs::write(
            meta.join("state.json"),
            r#"{"workspaces":{"ws1":{"localDir":true,"repos":[]}}}"#,
        )
        .unwrap();

        let got = facts(&meta, "ws1");

        assert_eq!(
            (
                got.local_dir,
                got.repos,
                got.fault.map(|why| why.to_string())
            ),
            (
                false,
                None,
                Some("state.json: workspaces.ws1.repos is an array, not a mapping".to_owned())
            )
        );
    }

    #[test]
    fn one_damaged_claim_keeps_the_names_and_the_review_mark() {
        let (_dir, root) = root();
        std::fs::create_dir_all(root.join(".overbridge")).unwrap();
        let meta = root.join(".overbridge");
        std::fs::write(
            meta.join("state.json"),
            r#"{"workspaces":{"ws1":{"review":{},"repos":{"app":{},"lib":1}}}}"#,
        )
        .unwrap();

        let got = facts(&meta, "ws1");

        assert_eq!(
            (got.review, got.repos, got.fault.is_some()),
            (true, Some(vec!["app".to_owned(), "lib".to_owned()]), true)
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
