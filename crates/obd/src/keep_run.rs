//! The keep timer: obd runs `overbridge keep tick` every `KEEP_EVERY`, so the tab and agent keepers
//! and the session-end reaper run whether or not a sidebar is open, and once however many are.
//!
//! The tick reopens a missing orchestration tab, brings Claude back in the tab in view, removes the
//! workspaces whose session ended for good with their work pushed, and publishes the reaper's marks
//! for the sidebars. It opens panes and removes workspaces, so it runs as a bounded child in the
//! daemon's session view, like the sweep (`sweep_run`). A tick due while one still runs is skipped,
//! never stacked.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ob_automation::Note;
use serde_json::Value;

use crate::export_run::ob_program;
use crate::live::MachineStore;

/// How often the keepers run: a closed Claude pane or a reapable workspace waits at most this long.
pub(crate) const KEEP_EVERY: Duration = Duration::from_secs(10);

/// How long one tick may run before it is killed.
const CHILD_LIMIT: Duration = Duration::from_mins(1);

struct Inner {
    root: PathBuf,
    program: OsString,
    every: Duration,
    running: AtomicBool,
    machine: Arc<MachineStore>,
    last: Mutex<Option<Instant>>,
}

#[derive(Clone)]
pub(crate) struct KeepHandle {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for KeepHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("KeepHandle").finish_non_exhaustive()
    }
}

impl KeepHandle {
    #[must_use]
    pub(crate) fn new(
        root: &Path,
        program: OsString,
        every: Duration,
        machine: Arc<MachineStore>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                root: root.to_path_buf(),
                program,
                every,
                running: AtomicBool::new(false),
                machine,
                last: Mutex::new(None),
            }),
        }
    }

    /// Uses the `ob` binary the daemon finds.
    #[must_use]
    pub(crate) fn live(root: &Path, machine: Arc<MachineStore>) -> Self {
        Self::new(root, ob_program(), KEEP_EVERY, machine)
    }

    /// One beat of the daemon's timer: a background tick when one is due. Cheap when nothing is.
    pub(crate) fn tick(&self) {
        let inner = Arc::clone(&self.inner);

        tokio::spawn(async move {
            inner.run_once(Instant::now()).await;
        });
    }
}

impl Inner {
    /// True once per `every`, and never while a tick runs.
    fn due(&self, now: Instant) -> bool {
        if self.running.swap(true, Ordering::SeqCst) {
            return false;
        }
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);

        if last.is_some_and(|at| now.saturating_duration_since(at) < self.every) {
            self.running.store(false, Ordering::SeqCst);

            return false;
        }
        *last = Some(now);

        true
    }

    async fn child(&self) -> Result<(), String> {
        ob_meter::count_spawn(&self.program, ["keep"]);
        let mut cmd = tokio::process::Command::new(&self.program);

        cmd.args(["keep", "tick"])
            .env("OVERBRIDGE_ROOT", &self.root)
            .env("OVERBRIDGE_CALLER", "daemon")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let started = Instant::now();
        let child = crate::meter::ask(&mut cmd)
            .spawn()
            .map_err(|err| format!("could not start {}: {err}", self.program.to_string_lossy()))?;
        let mut out = tokio::time::timeout(CHILD_LIMIT, child.wait_with_output())
            .await
            .map_err(|_late| format!("keep tick timed out after {} s", CHILD_LIMIT.as_secs()))?
            .map_err(|err| format!("keep tick could not finish: {err}"))?;

        crate::meter::child("keep tick", started, &mut out.stderr);
        if let Some(marks) = marks_of(&out.stdout) {
            self.machine.keep_reap(marks);
        }

        if out.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&out.stderr);

        Err(stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map_or_else(
                || format!("keep tick failed: {}", out.status),
                str::to_owned,
            ))
    }

    /// True when a tick ran.
    async fn run_once(&self, now: Instant) -> bool {
        if !self.due(now) {
            return false;
        }

        if let Err(why) = self.child().await {
            tracing::warn!(%why, "keep tick failed");
            let why = why.clone();
            let log = ob_automation::root_log(&self.root, &crate::files::meta_dir(&self.root));
            tokio::task::spawn_blocking(move || log.note(&Note::idle(("keep", "tick"), &why)))
                .await
                .unwrap_or_default();
        }
        self.running.store(false, Ordering::SeqCst);

        true
    }
}

fn marks_of(stdout: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(stdout);
    let marks: Value = serde_json::from_str(text.lines().last()?).ok()?;

    marks.get("at").is_some().then_some(marks)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    /// A stand-in for `ob` that appends its arguments to `log`, so a test sees what the daemon ran.
    fn recorder(dir: &Path) -> (OsString, PathBuf) {
        let log = dir.join("calls");
        let script = dir.join("ob");

        std::fs::write(
            &script,
            format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
        )
        .expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("mode");

        (script.into_os_string(), log)
    }

    #[tokio::test]
    async fn one_tick_runs_per_interval_whoever_asks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (program, log) = recorder(dir.path());
        let keeper = KeepHandle::new(dir.path(), program, Duration::from_secs(10), Arc::default());
        let start = Instant::now();
        // two sidebars, one GUI: every caller reaches the same timer
        let other = keeper.clone();
        let ran = [
            keeper.inner.run_once(start).await,
            other.inner.run_once(start).await,
            keeper.inner.run_once(start + Duration::from_secs(9)).await,
            other.inner.run_once(start + Duration::from_secs(10)).await,
        ];

        assert_eq!(ran, [true, false, false, true]);
        assert_eq!(
            std::fs::read_to_string(log).expect("log"),
            "keep tick\nkeep tick\n"
        );
    }

    #[tokio::test]
    async fn the_marks_a_tick_prints_are_held() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("ob");
        std::fs::write(
            &script,
            "#!/bin/sh\necho '{\"at\":5,\"unsaved\":[\"a\"],\"faults\":{}}'\n",
        )
        .expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let machine = Arc::<MachineStore>::default();
        let keeper = KeepHandle::new(
            dir.path(),
            script.into_os_string(),
            Duration::ZERO,
            Arc::clone(&machine),
        );

        keeper.inner.run_once(Instant::now()).await;

        assert_eq!(machine.view()["reap"]["unsaved"], serde_json::json!(["a"]));
    }

    #[tokio::test]
    async fn a_tick_still_running_is_skipped_not_stacked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let keeper = KeepHandle::new(
            dir.path(),
            OsString::from("true"),
            Duration::ZERO,
            Arc::default(),
        );

        assert!(keeper.inner.due(Instant::now()));
        assert!(!keeper.inner.due(Instant::now()));
    }

    #[tokio::test]
    async fn a_failing_tick_is_survived_and_tried_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let keeper = KeepHandle::new(
            dir.path(),
            OsString::from("false"),
            Duration::ZERO,
            Arc::default(),
        );
        let first = keeper.inner.run_once(Instant::now()).await;
        let second = keeper.inner.run_once(Instant::now()).await;

        assert_eq!((first, second), (true, true));
    }
}
