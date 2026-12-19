//! Stopping an app: its `stop` command, then its whole process group.

use std::path::Path;

use thiserror::Error;

use crate::host::Host;
use crate::spec::{Found, Record, read_record, record_path};

const STOP_GRACE_MS: u64 = 5_000;
const KILL_GRACE_MS: u64 = 2_000;
const STOP_POLL_MS: u64 = 50;

/// Why an app could not be stopped.
#[derive(Debug, Error)]
pub enum StopError {
    /// The app's own `stop` command failed; `said` is what it printed.
    #[error("{id}: stop command failed (exit {code}): {said}")]
    Command {
        id: Box<str>,
        code: Box<str>,
        said: Box<str>,
    },
}

/// End the group of `pid`: `SIGTERM`, then `SIGKILL` once the grace is over.
pub fn kill_group(host: &dyn Host, pid: u32) {
    host.signal_group(pid, false);
    let mut waited = 0;

    while host.group_alive(pid) && waited < STOP_GRACE_MS {
        host.sleep_ms(STOP_POLL_MS);
        waited = waited.saturating_add(STOP_POLL_MS);
    }

    if host.group_alive(pid) {
        host.signal_group(pid, true);
        waited = 0;

        while host.group_alive(pid) && waited < KILL_GRACE_MS {
            host.sleep_ms(STOP_POLL_MS);
            waited = waited.saturating_add(STOP_POLL_MS);
        }
    }
}

/// The record id of a repo's browser panel (`overbridge browser open`); no app id starts with `@`.
const BROWSER_RECORD_ID: &str = "@browser";

/// End the process group a record names and remove the record; false when `repo` has no record for `id`.
pub fn kill_recorded(host: &dyn Host, root: &Path, ws: &str, repo: &str, id: &str) -> bool {
    let Some(record) = read_record(root, ws, repo, id) else {
        return false;
    };

    kill_group(host, record.pid);
    std::fs::remove_file(record_path(root, ws, repo, id)).unwrap_or_default();

    true
}

/// End the browser panel of every repo of `ws`, from its record alone. The workspace's own folder may be gone already.
pub fn close_browsers(host: &dyn Host, root: &Path, ws: &str) {
    let Ok(repos) = std::fs::read_dir(root.join(ws).join(".overbridge").join("apps")) else {
        return;
    };

    for repo in repos.filter_map(Result::ok) {
        if let Some(name) = repo.file_name().to_str() {
            kill_recorded(host, root, ws, name, BROWSER_RECORD_ID);
        }
    }
}

/// The repo and record of the live browser panel of `ws`, the first repo by name when several run; none when no record names a living pid.
#[must_use]
pub fn open_browser(
    root: &Path,
    ws: &str,
    alive: &dyn Fn(u32) -> bool,
) -> Option<(String, Record)> {
    let mut repos: Vec<String> = std::fs::read_dir(root.join(ws).join(".overbridge").join("apps"))
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|repo| repo.file_name().into_string().ok())
        .collect();

    repos.sort();

    repos.into_iter().find_map(|repo| {
        let record = read_record(root, ws, &repo, BROWSER_RECORD_ID)?;

        alive(record.pid).then_some((repo, record))
    })
}

/// Stop `found` in `ws` under the workspaces folder `root`; false when it has no record, so nothing ran.
///
/// # Errors
/// The app's `stop` command failed; its record and process stay.
pub fn stop_app(host: &dyn Host, root: &Path, ws: &str, found: &Found) -> Result<bool, StopError> {
    let spec = &found.spec;
    let Some(record) = read_record(root, ws, &found.repo, &spec.id) else {
        return Ok(false);
    };

    if let Some(cmd) = &spec.stop {
        match host.run(
            &crate::host::with_port(cmd, record.port),
            &found.dir.join(&spec.dir),
            None,
        ) {
            Some((0, _)) => {}
            failed => {
                let (code, said) = failed.map_or_else(
                    || ("null".to_owned(), String::new()),
                    |(code, said)| (code.to_string(), said),
                );

                return Err(StopError::Command {
                    id: spec.id.as_str().into(),
                    code: code.into(),
                    said: said.into(),
                });
            }
        }
    }
    kill_group(host, record.pid);
    std::fs::remove_file(record_path(root, ws, &found.repo, &spec.id)).unwrap_or_default();

    Ok(true)
}
