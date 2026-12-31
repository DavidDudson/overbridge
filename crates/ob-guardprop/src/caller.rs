//! Who a call speaks for: the workspace its folder and name agree on, or the orchestration tab at the root.

use ob_proc::tree::is_orchestration_tab;
use ob_proto::state_view::{self, StateError, Workspaces};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    /// Or the orchestration tab; none when the call speaks for no one.
    pub ws: Option<String>,
    pub admin: bool,
    /// Why `state.json` could not say whether `ws` is admin.
    pub fault: Option<String>,
}

/// A hidden folder is not a workspace.
fn folder_of(root: &Path, cwd: &Path) -> Option<String> {
    let first = cwd
        .strip_prefix(root)
        .ok()?
        .components()
        .next()?
        .as_os_str()
        .to_str()?
        .to_owned();

    (!first.starts_with('.')).then_some(first)
}

/// A state file that cannot be read is an error, which the caller counts as not admin, so a doubt grants no draft rights.
fn is_admin(meta: &Path, ws: &str) -> Result<bool, StateError> {
    let Some(state) = state_view::read(std::fs::read_to_string(meta.join("state.json")))? else {
        return Ok(false);
    };
    let record = Workspaces::of(&state)?.record(ws)?;

    Ok(record.is_some_and(|record| record.has("admin")))
}

/// `name` must agree with the folder, so a name set by hand cannot speak for another workspace. A tab speaks only from the root folder itself, which no workspace agent can stand in.
#[must_use]
pub fn caller(
    root: &Path,
    meta: &Path,
    cwd: &Path,
    name: Option<&str>,
    tab: Option<&str>,
) -> Caller {
    let name = name.filter(|named| !named.is_empty());
    let by_folder = folder_of(root, cwd);
    let bound = match (name, by_folder) {
        (Some(named), Some(folder)) if named == folder => Some(named.to_owned()),
        _ => None,
    };
    let named_tab = tab
        .filter(|found| !found.is_empty() && is_orchestration_tab(found))
        .filter(|_| name.is_none() && cwd == root);
    let ws = bound.or_else(|| named_tab.map(str::to_owned));
    let admin = ws
        .as_deref()
        .filter(|found| !is_orchestration_tab(found))
        .map_or(Ok(false), |found| is_admin(meta, found));

    Caller {
        ws,
        fault: admin.as_ref().err().map(ToString::to_string),
        admin: admin.unwrap_or(false),
    }
}

#[cfg(test)]
mod tests {
    use super::caller;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::path::Path;

    #[rstest]
    #[case("/r/alpha/app", Some("alpha"), None, Some("alpha"))]
    #[case("/r/alpha", Some("beta"), None, None)]
    #[case("/r/.hidden", Some("alpha"), None, None)]
    #[case("/r", Some("alpha"), None, None)]
    #[case("/r", None, Some("@requests"), Some("@requests"))]
    #[case("/r", Some(""), Some("@requests"), Some("@requests"))]
    #[case("/r/alpha", None, Some("@requests"), None)]
    #[case("/r", None, Some("stray"), None)]
    fn the_caller_is_the_workspace_the_folder_agrees_with(
        #[case] cwd: &str,
        #[case] name: Option<&str>,
        #[case] tab: Option<&str>,
        #[case] want: Option<&str>,
    ) {
        let got = caller(
            Path::new("/r"),
            Path::new("/r/.overbridge"),
            Path::new(cwd),
            name,
            tab,
        );

        assert_eq!(got.ws.as_deref(), want);
    }

    #[test]
    fn a_workspace_with_an_admin_mark_is_admin_and_an_unreadable_state_counts_as_none() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let meta = dir.path();
        let root = Path::new("/r");
        let at = |name: &str| caller(root, meta, &root.join(name), Some(name), None).admin;

        assert_eq!(at("alpha"), false);
        std::fs::write(
            meta.join("state.json"),
            r#"{"workspaces":{"alpha":{},"ops":{"admin":{}}}}"#,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!((at("alpha"), at("ops")), (false, true));
        std::fs::write(meta.join("state.json"), "{").unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(at("ops"), false);
        assert!(
            caller(root, meta, &root.join("ops"), Some("ops"), None)
                .fault
                .is_some_and(|why| why.starts_with("state.json: "))
        );
    }
}
