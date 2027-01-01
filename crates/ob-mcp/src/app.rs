use ob_shellview::Vocabulary;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ob_proto::identity::{BuildId, resolve_id};

use crate::exec::{FileSpill, Subprocess};
use crate::json::Json;
use crate::native::{InProcess, NATIVE_VAR, ServeHistory, enabled};
use crate::serve::serve;
use crate::server::{Server, Who, Withheld};
use crate::table::Table;

const OB_VAR: &str = "OVERBRIDGE_OB";

const DEFAULT_OB: &str = "ob";

/// A tab with no workspace is the orchestrator.
#[must_use]
pub fn who_is(tab: Option<&str>, name: Option<&str>) -> Who {
    let set = |value: Option<&str>| value.is_some_and(|text| !text.is_empty());

    if set(tab) && !set(name) {
        Who::Orchestrator
    } else {
        Who::Workspace
    }
}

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

/// Records that this session's tool server (`pid`) is up.
///
/// The guard bans the CLI in Bash only while a marker names a live server.
///
/// # Errors
/// The marker directory or file cannot be written.
pub fn write_marker(meta: &Path, key: &str, pid: u32, build: &BuildId) -> io::Result<()> {
    let path = marker_path(meta, key);

    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }

    let record = serde_json::json!({
        "pid": pid,
        "version": build.version,
        "buildTime": build.build_time,
    });

    fs::write(path, format!("{record}\n"))
}

pub fn clear_marker(meta: &Path, key: &str, pid: u32) {
    let path = marker_path(meta, key);
    let mine = fs::read_to_string(&path)
        .ok()
        .and_then(|item| Json::parse(&item).ok())
        .is_some_and(|value| value.get("pid") == Some(&Json::Num(f64::from(pid))));

    if mine {
        // already gone is fine
        let _removed = fs::remove_file(path);
    }
}

/// `<OVERBRIDGE_ROOT or ~/workspaces>/.overbridge`.
#[must_use]
pub fn meta_dir() -> Option<PathBuf> {
    let root = ob_fs::find_root(
        std::env::var_os("OVERBRIDGE_ROOT").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )?;

    Some(root.join(".overbridge"))
}

/// An empty `OVERBRIDGE_OB` counts as unset.
fn ob_program() -> OsString {
    std::env::var_os(OB_VAR)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from(DEFAULT_OB))
}

fn env_text(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error(transparent)]
    Table(#[from] crate::table::LoadError),
    #[error("cannot write the tool-server marker: {0}")]
    Marker(#[source] io::Error),
    #[error("stdio: {0}")]
    Stdio(#[source] io::Error),
}

/// # Errors
/// The embedded tool table does not load, the marker cannot be written, or stdio fails.
pub fn run_stdio(exec: Box<dyn crate::server::Exec>, withheld: Withheld) -> Result<(), ServeError> {
    let table = Table::embedded()?;
    let server = Server::new(table, exec, Box::new(FileSpill::from_env())).withholding(withheld);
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
        let build = resolve_id(
            env_text("OVERBRIDGE_VERSION").as_deref(),
            env_text("OVERBRIDGE_BUILD_TIME").as_deref(),
        );
        write_marker(meta, key, pid, &build).map_err(ServeError::Marker)?;
    }

    let outcome = serve(&server, who, io::stdin().lock(), io::stdout());

    if let Some((meta, key)) = &marker {
        clear_marker(meta, key, pid);
    }

    outcome.map_err(ServeError::Stdio)
}

/// # Errors
/// As `run_stdio`.
pub fn run_child(
    history: ServeHistory,
    vocabulary: Vocabulary,
    withheld: Withheld,
) -> Result<(), ServeError> {
    let child = Box::new(Subprocess::new(ob_program()));
    let commands = enabled(std::env::var(NATIVE_VAR).ok().as_deref());

    let ws = env_text("OVERBRIDGE_NAME").filter(|name| !name.is_empty());
    let inner =
        Box::new(InProcess::new(meta_dir(), commands, child, vocabulary).with_history(history));

    let recorded = crate::record::Recorded::new(inner, meta_dir(), ws);

    run_stdio(Box::new(recorded), withheld)
}

/// `run_child` for a binary with no providers: it serves no command in process, so none is judged
/// without the providers' vocabulary.
///
/// # Errors
/// As `run_stdio`.
pub fn run_forwarding() -> Result<(), ServeError> {
    let child = Box::new(Subprocess::new(ob_program()));
    let ws = env_text("OVERBRIDGE_NAME").filter(|name| !name.is_empty());

    let recorded = crate::record::Recorded::new(child, meta_dir(), ws);

    run_stdio(Box::new(recorded), std::collections::BTreeSet::new)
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
        write_marker(tmp.path(), "ws1", 42, &resolve_id(Some("v1"), None)).unwrap();
        let path = tmp.path().join("agent/ws1.mcp");
        let record: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            record,
            serde_json::json!({ "pid": 42, "version": "v1", "buildTime": null })
        );

        clear_marker(tmp.path(), "ws1", 7);
        assert!(path.exists(), "another process's marker stays");
        clear_marker(tmp.path(), "ws1", 42);
        assert!(!path.exists(), "its own marker goes");
        clear_marker(tmp.path(), "ws1", 42);
    }
}
