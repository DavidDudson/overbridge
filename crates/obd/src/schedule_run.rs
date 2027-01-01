//! The schedule timer: obd runs `overbridge schedule tick` while the root config declares schedules.
//!
//! The tick starts workspaces, so it runs as a child. One due while the last still runs is skipped.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use ob_automation::Note;
use ob_schedules::SchedulesSection;
use rustix::process::{Pid, Signal, kill_process_group};

use crate::export_run::ob_program;

/// How often due times are looked for: a run starts at most this late.
const TICK_EVERY: Duration = Duration::from_secs(30);

/// How long one tick may run: it starts the due schedules one after another.
const CHILD_LIMIT: Duration = Duration::from_mins(30);

struct Inner {
    root: PathBuf,
    program: OsString,
    limit: Duration,
    running: AtomicBool,
    last: Mutex<Option<Instant>>,
}

#[derive(Clone)]
pub(crate) struct ScheduleHandle {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for ScheduleHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("ScheduleHandle").finish_non_exhaustive()
    }
}

impl ScheduleHandle {
    #[must_use]
    pub(crate) fn new(root: &Path, program: OsString) -> Self {
        Self {
            inner: Arc::new(Inner {
                root: root.to_path_buf(),
                program,
                limit: CHILD_LIMIT,
                running: AtomicBool::new(false),
                last: Mutex::new(None),
            }),
        }
    }

    /// Uses the `ob` binary the daemon finds.
    #[must_use]
    pub(crate) fn live(root: &Path) -> Self {
        Self::new(root, ob_program())
    }

    fn marks(&self) -> PathBuf {
        crate::files::meta_dir(&self.inner.root).join("schedules.json")
    }

    /// Whether any schedule is declared, which keeps the daemon up: nothing would start it again when one is due.
    pub(crate) fn declared(&self) -> bool {
        let read = ob_config::read_root_text(&self.inner.root.join("config.yml"));
        let parse = |text: &str| ob_config::parse_yaml(text, "config.yml").ok();

        // a config mid-edit must not let the daemon go while a schedule was running
        SchedulesSection::of_root(read, parse)
            .map_or_else(|| self.marks().exists(), |section| !section.jobs.is_empty())
    }

    /// One beat of the daemon's timer: a background tick when one is due.
    pub(crate) fn tick(&self) {
        let handle = self.clone();

        tokio::spawn(async move {
            handle.run_once(Instant::now()).await;
        });
    }

    /// True once per interval, and never while a tick runs.
    fn due(&self, now: Instant) -> bool {
        if self.inner.running.swap(true, Ordering::SeqCst) {
            return false;
        }
        let mut last = self
            .inner
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner);

        if last.is_some_and(|at| now.saturating_duration_since(at) < TICK_EVERY) {
            self.inner.running.store(false, Ordering::SeqCst);

            return false;
        }
        *last = Some(now);

        true
    }

    /// True when a tick ran. The marks of removed schedules are pruned once more after the last is removed.
    async fn run_once(&self, now: Instant) -> bool {
        if !self.due(now) {
            return false;
        }
        let wanted = self.declared() || self.marks().exists();

        if wanted && let Err(why) = self.child().await {
            tracing::warn!(%why, "schedule tick failed");
            let log = ob_automation::root_log(
                &self.inner.root,
                &crate::files::meta_dir(&self.inner.root),
            );
            tokio::task::spawn_blocking(move || log.note(&Note::idle(("schedule", "tick"), &why)))
                .await
                .unwrap_or_default();
        }
        self.inner.running.store(false, Ordering::SeqCst);

        wanted
    }

    async fn child(&self) -> Result<(), String> {
        let program = &self.inner.program;
        ob_meter::count_spawn(program, ["schedule"]);
        let mut cmd = tokio::process::Command::new(program);

        cmd.args(["schedule", "tick"])
            .env("OVERBRIDGE_ROOT", &self.inner.root)
            .env("OVERBRIDGE_CALLER", "daemon")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .process_group(0)
            .kill_on_drop(true);
        let started = Instant::now();
        let child = crate::meter::ask(&mut cmd)
            .spawn()
            .map_err(|err| format!("could not start {}: {err}", program.to_string_lossy()))?;
        let group = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw);
        let limit = self.inner.limit;
        let Ok(done) = tokio::time::timeout(limit, child.wait_with_output()).await else {
            // its `start` and git children must not outlive the tick's lock
            if let Some(group) = group {
                let _gone = kill_process_group(group, Signal::KILL);
            }

            return Err(format!(
                "schedule tick timed out after {} s",
                limit.as_secs()
            ));
        };
        let mut out = done.map_err(|err| format!("schedule tick could not finish: {err}"))?;

        crate::meter::child("schedule tick", started, &mut out.stderr);
        if out.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        let said = stderr.lines().rev().find(|line| !line.trim().is_empty());

        Err(said.map_or_else(
            || format!("schedule tick failed: {}", out.status),
            str::to_owned,
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    const DECLARED: &str =
        "schedules:\n  jobs:\n    nightly: { cron: '0 3 * * *', repo: app, task: audit }\n";

    #[tokio::test]
    async fn a_tick_runs_only_while_a_schedule_is_declared_and_once_per_interval() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (script, log) = (dir.path().join("ob"), dir.path().join("calls"));
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
        )
        .expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let timer = ScheduleHandle::new(dir.path(), script.into_os_string());
        let start = Instant::now();

        let none = timer.run_once(start).await;
        std::fs::write(dir.path().join("config.yml"), DECLARED).expect("config");
        let soon = timer.run_once(start + Duration::from_secs(1)).await;
        let later = timer.run_once(start + TICK_EVERY).await;

        assert_eq!([none, soon, later], [false, false, true]);
        assert_eq!(
            std::fs::read_to_string(log).expect("calls"),
            "schedule tick\n"
        );
    }

    /// Whether process `pid` ends. A killed orphan stays a zombie until its new parent reaps it.
    async fn ends(pid: &str) -> bool {
        let stat = format!("/proc/{pid}/stat");
        let gone = async {
            while std::fs::read_to_string(&stat).is_ok_and(|text| !text.contains(") Z ")) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };

        tokio::time::timeout(Duration::from_secs(2), gone)
            .await
            .is_ok()
    }

    #[tokio::test]
    async fn a_tick_past_its_limit_takes_its_children_with_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (script, pid) = (dir.path().join("ob"), dir.path().join("pid"));
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nsleep 60 &\necho $! > '{}'\nwait\n",
                pid.display()
            ),
        )
        .expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let mut timer = ScheduleHandle::new(dir.path(), script.into_os_string());
        Arc::get_mut(&mut timer.inner).expect("sole owner").limit = Duration::from_millis(500);

        let said = timer.child().await;

        assert!(said.is_err(), "{said:?}");
        let child = std::fs::read_to_string(pid).expect("pid");
        assert!(ends(child.trim()).await, "the grandchild outlived the tick");
    }
}
