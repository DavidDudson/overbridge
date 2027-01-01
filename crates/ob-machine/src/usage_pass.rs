//! The usage pass: sample every process into `<meta>/usage.json`; the series is `usage_record`.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

use ob_proc::model::ProcInfo;
use ob_proc::subagents;
use ob_proc::usage;
use ob_proto::state_view::{self, StateError, Workspaces};

/// A snapshot older than this is not compared against.
pub const COMPARABLE_MS: f64 = 60_000.0;

/// The workspace names `state.json` lists; none when there is no file.
///
/// # Errors
/// The file is damaged.
pub fn known_workspaces(meta: &Path) -> Result<HashSet<String>, StateError> {
    let Some(state) = state_view::read(fs::read_to_string(meta.join("state.json")))? else {
        return Ok(HashSet::new());
    };

    Ok(Workspaces::of(&state)?.fields().keys().cloned().collect())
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

/// What a sample is read against.
#[derive(Debug, Clone, Copy, Default)]
pub struct Against<'a> {
    pub previous: Option<&'a usage::Snapshot>,
    /// GPU share by pid; none where it cannot be read.
    pub gpu: Option<&'a BTreeMap<u32, f64>>,
}

impl<'a> Against<'a> {
    /// For a sample nobody reads GPU figures from.
    #[must_use]
    pub const fn cpu(previous: Option<&'a usage::Snapshot>) -> Self {
        Self {
            previous,
            gpu: None,
        }
    }
}

/// Sample `procs` now, measured against `previous` (CPU shares need an earlier sample to average over).
///
/// # Errors
/// `state.json` is damaged, so no process can be told apart from one whose workspace is gone.
pub fn sample(
    root: &Path,
    meta: &Path,
    procs: &[ProcInfo],
    now_ms: f64,
    Against { previous, gpu }: Against<'_>,
) -> Result<usage::Snapshot, StateError> {
    let previous = previous.filter(|item| now_ms - item.at < COMPARABLE_MS);
    let root_text = root.to_string_lossy();
    let known = known_workspaces(meta)?;
    let subagents =
        |ws: &str| subagents::list(&meta.join("agent").join(format!("{ws}.sub")), now_ms);

    Ok(usage::snapshot(&usage::Input {
        procs,
        root: &root_text,
        server_pid: server_pid(meta),
        live_host: None,
        known: &known,
        subagents: &subagents,
        previous,
        gpu,
        now: now_ms,
    }))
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

        let mut got: Vec<_> = known_workspaces(dir.path()).unwrap().into_iter().collect();
        got.sort();

        assert_eq!(got, ["a", "b"]);
        assert!(known_workspaces(meta_with(&[]).path()).unwrap().is_empty());
    }

    #[test]
    fn a_damaged_state_is_reported() {
        for (bad, want) in [
            ("{}", "state.json: workspaces is missing, not a mapping"),
            ("[]", "state.json: expected a mapping, got an array"),
        ] {
            let dir = meta_with(&[("state.json", bad)]);

            assert_eq!(
                known_workspaces(dir.path()).map_err(|err| err.to_string()),
                Err(want.to_owned()),
                "{bad}"
            );
            assert!(
                sample(dir.path(), dir.path(), &[], 0.0, Against::default()).is_err(),
                "{bad}"
            );
        }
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
}
