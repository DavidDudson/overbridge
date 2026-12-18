//! Stopping an app: its `stop` command, then its whole process group.

use std::path::Path;

use thiserror::Error;

use crate::host::Host;
use crate::spec::{Found, read_record, record_path};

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
