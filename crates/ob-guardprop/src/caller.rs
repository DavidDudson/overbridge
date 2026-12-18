//! Who a call speaks for: the workspace its folder and name agree on, or the orchestration tab at the root.

use ob_proc::ProcFs;
use ob_proc::tree::{ancestry, by_pid_of, is_orchestration_tab};
use std::path::Path;

/// The workspace a call is bound to, and whether it may draft any proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    /// The workspace, or the orchestration tab; none when the call speaks for no one.
    pub ws: Option<String>,
    /// Whether that workspace is an admin workspace.
    pub admin: bool,
}

/// Whether an agent runs this process: `CLAUDECODE` is set, or an ancestor is `claude` or `agy`.
#[must_use]
pub fn under_agent() -> bool {
    if std::env::var("CLAUDECODE").is_ok_and(|value| !value.is_empty()) {
        return true;
    }
    let Some(procs) = ProcFs::system().and_then(|fs| fs.list_proc_info(&[], false)) else {
        return false;
    };

    ancestry(&by_pid_of(&procs), std::process::id())
        .iter()
        .any(|proc| proc.comm == "claude" || proc.comm == "agy")
}

/// The first folder of `cwd` under `root`, unless it is hidden.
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

/// Whether `ws` is an admin workspace; a state file that cannot be read counts as none, so a doubt grants no draft rights.
fn is_admin(meta: &Path, ws: &str) -> bool {
    let text = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return false,
    };

    serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|state| {
        state
            .get("workspaces")
            .and_then(|all| all.get(ws))
            .is_some_and(|found| found.get("admin").is_some())
    })
}

/// The caller for a process in `cwd` under `root`, named `name` and on orchestration tab `tab`.
///
/// `name` must agree with the folder, so a name set by hand cannot speak for another workspace. A tab speaks only from the root
/// folder itself, which no workspace agent can stand in.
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
        .is_some_and(|found| !is_orchestration_tab(found) && is_admin(meta, found));

    Caller { ws, admin }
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
    }
}
