//! The usage pass: sample every process into `<meta>/usage.json`. Ports `sampleMeasured` and `writeUsage`
//! (`src/usage-sample.ts`, `src/usage-file.ts`); the series is `usage_record`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use ob_proc::model::ProcInfo;
use ob_proc::subagents;
use ob_proc::tree::{LiveHostInput, live_host_of};
use ob_proc::usage;

/// A snapshot older than this (twice `USAGE_MAX_AGE_MS` in TS) is not compared against.
pub const COMPARABLE_MS: f64 = 60_000.0;

/// `<meta>/usage.json`.
#[must_use]
pub fn usage_path(meta: &Path) -> PathBuf {
    meta.join("usage.json")
}

/// The last sample; `None` when the file is missing or not a snapshot.
#[must_use]
pub fn read_usage(meta: &Path) -> Option<usage::Snapshot> {
    serde_json::from_str(&fs::read_to_string(usage_path(meta)).ok()?).ok()
}

/// The workspace names `state.json` lists; empty when it cannot be read.
#[must_use]
pub fn known_workspaces(meta: &Path) -> HashSet<String> {
    fs::read_to_string(meta.join("state.json"))
        .ok()
        .and_then(|time| serde_json::from_str::<serde_json::Value>(&time).ok())
        .and_then(|value| {
            value
                .get("workspaces")?
                .as_object()
                .map(|item| item.keys().cloned().collect())
        })
        .unwrap_or_default()
}

/// The session `overbridge up` last launched: the last line of `launch.log` is `<time> tmux <session> <action> ...`.
#[must_use]
pub fn live_session(meta: &Path) -> Option<String> {
    let text = fs::read_to_string(meta.join("launch.log")).ok()?;
    let mut words = text.trim_end().lines().next_back()?.split(' ');
    let (_time, word, session) = (words.next()?, words.next()?, words.next()?);
    (word == "tmux" && !session.is_empty()).then(|| session.to_owned())
}

/// The pid in `<meta>/server.pid` (obd's own when it fronts the server).
#[must_use]
pub fn server_pid(meta: &Path) -> Option<u32> {
    fs::read_to_string(meta.join("server.pid"))
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|item| *item > 0)
}

/// Sample `procs` now, measured against the last stored sample when it is recent enough to average over.
#[must_use]
pub fn sample(root: &Path, meta: &Path, procs: &[ProcInfo], now_ms: f64) -> usage::Snapshot {
    let previous = read_usage(meta).filter(|item| now_ms - item.at < COMPARABLE_MS);

    sample_against(root, meta, procs, now_ms, previous.as_ref())
}

/// Sample `procs` now, measured against `previous` (CPU shares need an earlier sample to average over).
#[must_use]
pub fn sample_against(
    root: &Path,
    meta: &Path,
    procs: &[ProcInfo],
    now_ms: f64,
    previous: Option<&usage::Snapshot>,
) -> usage::Snapshot {
    let root_text = root.to_string_lossy();
    let live_host = live_session(meta).and_then(|session| {
        live_host_of(&LiveHostInput {
            procs,
            root: &root_text,
            session: &session,
        })
        .map(|headers| headers.pid)
    });
    let known = known_workspaces(meta);
    let subagents =
        |ws: &str| subagents::list(&meta.join("agent").join(format!("{ws}.sub")), now_ms);

    usage::snapshot(&usage::Input {
        procs,
        root: &root_text,
        server_pid: server_pid(meta),
        live_host,
        known: &known,
        subagents: &subagents,
        previous,
        now: now_ms,
    })
}

/// Write `usage.json` 0600 (it holds every workspace process's command line), atomically.
///
/// # Errors
///
/// Returns `Err` when the snapshot cannot be serialised or the file cannot be written.
pub fn write_usage(meta: &Path, snapshot: &usage::Snapshot) -> std::io::Result<()> {
    let file = usage_path(meta);
    let text = format!("{}\n", serde_json::to_string(snapshot)?);
    ob_fs::write_atomic_mode(&file, text.as_bytes(), 0o600).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn meta_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            fs::write(dir.path().join(name), text).unwrap();
        }
        dir
    }

    #[test]
    fn state_workspaces_are_the_known_set() {
        let dir = meta_with(&[(
            "state.json",
            r#"{"version":1,"workspaces":{"a":{},"b":{}}}"#,
        )]);

        let mut got: Vec<_> = known_workspaces(dir.path()).into_iter().collect();
        got.sort();

        assert_eq!(got, ["a", "b"]);
        assert!(known_workspaces(meta_with(&[]).path()).is_empty());
    }

    #[test]
    fn live_session_is_the_last_tmux_launch() {
        let dir = meta_with(&[("launch.log", "1 tmux old up\n2 tmux live up x\n")]);

        assert_eq!(live_session(dir.path()).as_deref(), Some("live"));
        assert_eq!(
            live_session(meta_with(&[("launch.log", "2 zellij s up\n")]).path()),
            None
        );
    }

    #[test]
    fn server_pid_must_be_positive() {
        assert_eq!(
            server_pid(meta_with(&[("server.pid", "12\n")]).path()),
            Some(12)
        );
        assert_eq!(server_pid(meta_with(&[("server.pid", "0")]).path()), None);
        assert_eq!(server_pid(meta_with(&[("server.pid", "x")]).path()), None);
    }

    #[test]
    fn sample_is_stored_0600_and_read_back() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = meta_with(&[]);

        let snap = sample(Path::new("/ws"), dir.path(), &[], 1_000.0);
        write_usage(dir.path(), &snap).unwrap();

        assert_eq!(read_usage(dir.path()), Some(snap));
        let mode = fs::metadata(usage_path(dir.path()))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
