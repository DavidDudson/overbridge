//! The warm-up beat: `overbridge check --warm` as a bounded child, while the root config has a `warm`
//! block. The child builds each new default-branch commit once and yields to every check.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How often a new commit is looked for.
const EVERY: Duration = Duration::from_mins(1);
/// Longer than the child's own limit on a build, so the child ends its commands itself.
const CHILD_LIMIT: Duration = Duration::from_mins(35);
/// Longer than the child takes to end its build.
const STOP_GRACE_MS: u64 = 5_000;

/// TERM first, so the child ends its build, which runs in a group of its own.
async fn stop(group: Option<u32>) {
    let Some(pid) = group else {
        return;
    };
    let ended = tokio::task::spawn_blocking(move || {
        ob_checkq::run::kill_group(i64::from(pid), STOP_GRACE_MS);
    });

    if let Err(why) = ended.await {
        tracing::warn!("check --warm could not be stopped: {why}");
    }
}

#[derive(Debug)]
pub(crate) struct Warm {
    root: PathBuf,
    program: OsString,
    /// When the last child started.
    last: Mutex<Option<Instant>>,
    /// Held across a child's run, so one runs at a time.
    running: tokio::sync::Mutex<()>,
}

/// True when the root config names a repo to warm.
fn configured(root: &Path) -> bool {
    ob_config::read_root_text(&root.join("config.yml"))
        .ok()
        .and_then(|text| ob_config::parse_yaml(&text, "config.yml").ok())
        .is_some_and(|top| {
            top.pointer("/warm/repos")
                .and_then(serde_json::Value::as_object)
                .is_some_and(|repos| !repos.is_empty())
        })
}

impl Warm {
    pub(crate) fn new(root: &Path, program: OsString) -> Self {
        Self {
            root: root.to_path_buf(),
            program,
            last: Mutex::new(None),
            running: tokio::sync::Mutex::new(()),
        }
    }

    /// True once per [`EVERY`].
    fn claim(&self, now: Instant) -> bool {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let due = last.is_none_or(|at| now.saturating_duration_since(at) >= EVERY);

        if due {
            *last = Some(now);
        }
        due
    }

    /// One beat: a child when one is due and none runs. True when it ran.
    pub(crate) async fn run_once(&self, now: Instant) -> bool {
        let Ok(_running) = self.running.try_lock() else {
            return false;
        };

        if !self.claim(now) || !configured(&self.root) {
            return false;
        }
        ob_meter::count_spawn(&self.program, ["check"]);
        let mut cmd = tokio::process::Command::new(&self.program);

        cmd.args(["check", "--warm"])
            .env("OVERBRIDGE_ROOT", &self.root)
            .env("OVERBRIDGE_CALLER", "daemon")
            .current_dir(&self.root)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .process_group(0);
        let started = Instant::now();
        let spawned = crate::meter::ask(&mut cmd).spawn();
        let child = match spawned {
            Ok(child) => child,
            Err(why) => {
                tracing::warn!("check --warm could not start: {why}");

                return true;
            }
        };

        let group = child.id();
        match tokio::time::timeout(CHILD_LIMIT, child.wait_with_output()).await {
            Ok(Ok(mut out)) => {
                crate::meter::child("check --warm", started, &mut out.stderr);
                for line in String::from_utf8_lossy(&out.stderr).lines() {
                    tracing::info!("{line}");
                }
            }
            Ok(Err(why)) => tracing::warn!("check --warm could not finish: {why}"),
            Err(_late) => {
                tracing::warn!("check --warm timed out");
                stop(group).await;
            }
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_child_runs_once_a_minute_and_only_with_a_warm_block() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("config.yml");
        let warm = Warm::new(dir.path(), OsString::from("true"));
        let start = Instant::now();

        std::fs::write(&config, "lsp:\n  enabled: false\n").expect("config");
        let unset = warm.run_once(start).await;
        std::fs::write(&config, "warm:\n  repos:\n    app:\n      - make\n").expect("config");
        let soon = warm.run_once(start + Duration::from_secs(59)).await;
        let due = warm.run_once(start + EVERY).await;

        assert_eq!((unset, soon, due), (false, false, true));
    }
}
