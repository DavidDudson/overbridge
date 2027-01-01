//! Starting holders for obd's sessions, and what a restarted obd needs to supervise the ones it finds again.
//!
//! A holder is `obd hold`: a detached process that owns one agent's terminal (`ob_pty::holder`). A supervised session also leaves its
//! spawn body next to its holder, so the obd that adopts it can start the agent again the way the first one would have.

use std::io;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::thread;

use ob_proto::identity::BuildId;
use ob_pty::Size;
use ob_pty::holder::{Launch, Stop};
use rustix::process::{Pid, Signal, kill_process_group};

use crate::session_route::SpawnBody;

/// Where holders keep their files, under the meta directory.
#[must_use]
pub fn holders_dir(meta: &Path) -> PathBuf {
    meta.join("holders")
}

/// Starts `<exe> hold` for each holder, in a process group of its own so a signal to obd never reaches it.
#[derive(Debug, Clone)]
pub struct ProcessLaunch {
    pub exe: PathBuf,
}

impl Launch for ProcessLaunch {
    fn launch(&self, dir: &Path, stem: &str, size: Size, scrollback: usize) -> io::Result<Stop> {
        let mut command = Command::new(&self.exe);
        ob_meter::count_spawn(&self.exe, ["hold"]);
        let mut child = ob_spawn::scrub_command(&mut command)
            .arg("hold")
            .arg("--dir")
            .arg(dir)
            .arg("--stem")
            .arg(stem)
            .arg("--rows")
            .arg(size.rows.to_string())
            .arg("--cols")
            .arg(size.cols.to_string())
            .arg("--scrollback")
            .arg(scrollback.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        // its group is the holder alone: the agent has its own session, and hears the terminal hang up
        let group = Pid::from_child(&child);
        let (stop, stopped) = channel::<()>();
        // a holder that leaves while obd runs must not stay a zombie, but is reaped only once its start is settled:
        // until then no other process can take its group id
        thread::Builder::new()
            .name("obd-holder-reap".into())
            .spawn(move || {
                if stopped.recv().is_ok() {
                    kill_process_group(group, Signal::KILL).unwrap_or_default();
                }
                drop(child.wait());
            })?;

        Ok(Box::new(move || stop.send(()).unwrap_or_default()))
    }
}

fn body_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.body"))
}

/// The build holder `stem` recorded at its start.
#[must_use]
pub fn build_of(dir: &Path, stem: &str) -> Option<BuildId> {
    let text = std::fs::read(ob_pty::holder::version_path(dir, stem)).ok()?;
    let record: serde_json::Value = serde_json::from_slice(&text).ok()?;

    Some(BuildId {
        version: record.get("version")?.as_str()?.to_owned(),
        build_time: record.get("buildTime").and_then(serde_json::Value::as_f64),
    })
}

/// Remember how `body`'s session is supervised, for an obd that finds its holder again.
pub fn write_body(dir: &Path, body: &SpawnBody) -> bool {
    let Ok(text) = serde_json::to_vec(body) else {
        return false;
    };
    // the parked folder does not exist until something is parked
    drop(std::fs::create_dir_all(dir));
    if let Err(err) = ob_fs::write_atomic(&body_path(dir, &body.id), &text) {
        tracing::warn!(session = %body.id, error = %err, "could not record how the session is supervised; a restart will not supervise it");
        return false;
    }

    true
}

/// How session `id` is supervised, when it was recorded.
#[must_use]
pub fn read_body(dir: &Path, id: &str) -> Option<SpawnBody> {
    serde_json::from_slice(&std::fs::read(body_path(dir, id)).ok()?).ok()
}

/// Forget how session `id` was supervised: it ended for good.
pub fn remove_body(dir: &Path, id: &str) {
    drop(std::fs::remove_file(body_path(dir, id)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recorded_body_comes_back_until_it_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let body: SpawnBody = serde_json::from_str(
            r#"{"id":"agent-w","cwd":"/x","supervise":{"ws":"w","meta":"/m","head":["claude"],"extra":[],"tail":[]}}"#,
        )
        .unwrap();

        write_body(dir.path(), &body);
        assert_eq!(read_body(dir.path(), "agent-w"), Some(body));
        remove_body(dir.path(), "agent-w");
        assert_eq!(read_body(dir.path(), "agent-w"), None);
    }
}
