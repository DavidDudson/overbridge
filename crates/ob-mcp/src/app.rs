//! The process around the server: who the caller is, the marker the guard reads, and the CLI to run.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::exec::{FileSpill, Subprocess};
use crate::json::Json;
use crate::native::{InProcess, NATIVE_VAR, enabled};
use crate::serve::serve;
use crate::server::{Server, Who};
use crate::table::Table;

/// The environment variable naming the `ob` binary that runs each call.
const OB_VAR: &str = "OVERBRIDGE_OB";

/// The `ob` binary when `OVERBRIDGE_OB` is unset: `ob` on `PATH`.
const DEFAULT_OB: &str = "ob";

/// Which kind of caller this process serves, from the environment Claude gave it: a tab with no workspace is the orchestrator.
#[must_use]
pub fn who_is(tab: Option<&str>, name: Option<&str>) -> Who {
    let set = |value: Option<&str>| value.is_some_and(|text| !text.is_empty());

    if set(tab) && !set(name) {
        Who::Orchestrator
    } else {
        Who::Workspace
    }
}

/// The session key for the marker: the workspace name, else the tab, else none.
pub fn marker_key(tab: Option<&str>, name: Option<&str>) -> String {
    [name, tab]
        .into_iter()
        .flatten()
        .find(|text| !text.is_empty())
        .map_or_else(String::new, String::from)
}

fn marker_path(meta: &Path, key: &str) -> PathBuf {
    meta.join("agent").join(format!("{key}.mcp"))
}

/// Record that this session's tool server (process `pid`) is up.
///
/// The guard bans the CLI in Bash only while a marker names a live server.
///
/// # Errors
///
/// Returns the I/O error when the marker directory or file cannot be written.
pub fn write_marker(meta: &Path, key: &str, pid: u32) -> io::Result<()> {
    let path = marker_path(meta, key);

    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }

    fs::write(path, format!("{{\"pid\":{pid}}}\n"))
}

/// Remove the marker if it is still this process's.
pub fn clear_marker(meta: &Path, key: &str, pid: u32) {
    let path = marker_path(meta, key);
    let mine = fs::read_to_string(&path)
        .ok()
        .and_then(|item| Json::parse(&item).ok())
        .is_some_and(|value| value.get("pid") == Some(&Json::Num(f64::from(pid))));

    if mine {
        // already gone is fine: the goal is no marker
        let _removed = fs::remove_file(path);
    }
}

/// The meta directory: `<OVERBRIDGE_ROOT or ~/workspaces>/.overbridge`.
pub fn meta_dir() -> Option<PathBuf> {
    let root = std::env::var_os("OVERBRIDGE_ROOT")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|head| PathBuf::from(head).join("workspaces")))?;

    Some(root.join(".overbridge"))
}

/// The program that runs a call: `OVERBRIDGE_OB` (an empty value counts as unset), else `ob`, which answers a ported command itself and runs the
/// TypeScript CLI for the rest.
fn ob_program() -> OsString {
    std::env::var_os(OB_VAR)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from(DEFAULT_OB))
}

fn env_text(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

/// Why the tool server stopped.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// The embedded tool table does not load.
    #[error(transparent)]
    Table(#[from] crate::table::LoadError),
    /// The marker file could not be written.
    #[error("cannot write the tool-server marker: {0}")]
    Marker(#[source] io::Error),
    /// Reading stdin or writing stdout failed.
    #[error("stdio: {0}")]
    Stdio(#[source] io::Error),
}

/// Serve stdin to stdout as this process's caller, running each call through `exec` until stdin closes.
///
/// # Errors
///
/// Returns a `ServeError` when the embedded tool table does not load, the marker cannot be written, or reading stdin or
/// writing stdout fails.
pub fn run_stdio(exec: Box<dyn crate::server::Exec>) -> Result<(), ServeError> {
    let table = Table::embedded()?;
    let server = Server::new(table, exec, Box::new(FileSpill::from_env()));
    let (tab, name) = (env_text("OVERBRIDGE_TAB"), env_text("OVERBRIDGE_NAME"));
    let who = who_is(tab.as_deref(), name.as_deref());
    let key = marker_key(tab.as_deref(), name.as_deref());
    let marker = if key.is_empty() {
        None
    } else {
        meta_dir().map(|module| (module, key))
    };
    let pid = std::process::id();

    if let Some((meta, key)) = &marker {
        write_marker(meta, key, pid).map_err(ServeError::Marker)?;
    }

    let outcome = serve(&server, who, io::stdin().lock(), io::stdout());

    if let Some((meta, key)) = &marker {
        clear_marker(meta, key, pid);
    }

    outcome.map_err(ServeError::Stdio)
}

/// `run_stdio` with the CLI run as a child process.
///
/// # Errors
///
/// Returns the same errors as `run_stdio`.
pub fn run_child() -> Result<(), ServeError> {
    let child = Box::new(Subprocess::new(ob_program()));
    let commands = enabled(std::env::var(NATIVE_VAR).ok().as_deref());

    let ws = env_text("OVERBRIDGE_NAME").filter(|name| !name.is_empty());
    let inner = Box::new(InProcess::new(meta_dir(), commands, child));

    run_stdio(Box::new(crate::record::Recorded::new(
        inner,
        meta_dir(),
        ws,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case(Some("@root"), None, Who::Orchestrator)]
    #[case(Some("@root"), Some(""), Who::Orchestrator)]
    #[case(Some("@root"), Some("ws1"), Who::Workspace)]
    #[case(None, Some("ws1"), Who::Workspace)]
    #[case(None, None, Who::Workspace)]
    #[case(Some(""), None, Who::Workspace)]
    fn who(#[case] tab: Option<&str>, #[case] name: Option<&str>, #[case] want: Who) {
        assert_eq!(who_is(tab, name), want);
    }

    #[test]
    fn the_marker_key_prefers_the_workspace() {
        assert_eq!(marker_key(Some("@root"), Some("ws1")), "ws1");
        assert_eq!(marker_key(Some("@root"), Some("")), "@root");
        assert_eq!(marker_key(None, None), "");
    }

    #[test]
    fn a_marker_is_written_and_only_its_owner_clears_it() {
        let tmp = tempfile::tempdir().unwrap();
        write_marker(tmp.path(), "ws1", 42).unwrap();
        let path = tmp.path().join("agent/ws1.mcp");
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"pid\":42}\n");

        clear_marker(tmp.path(), "ws1", 7);
        assert!(path.exists(), "another process's marker stays");
        clear_marker(tmp.path(), "ws1", 42);
        assert!(!path.exists(), "its own marker goes");
        clear_marker(tmp.path(), "ws1", 42);
    }
}
