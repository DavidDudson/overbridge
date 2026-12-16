//! The shell of the priority pass.
//!
//! The process list with each process's `OVERBRIDGE_NAME`, renice per thread, macOS
//! `taskpolicy`, the workspaces' classes from state and their top caches, and `cpu-priority.json`. The decisions are in `priority`.

use crate::pass::PassError;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_proc::model::{EnvProc, ProcInfo};
use ob_proc::{ProcCache, Procs};
use ob_spawn::wait_within;
use rustix::process::{Pid, setpriority_process};
use serde_json::Value;
use tokio::runtime::Handle;

use crate::files::pid_alive;
use crate::priority::{
    BackgroundPolicy, PriorityClass, PriorityConfig, PriorityEffects, PriorityProcs,
    PriorityReport, WORKSPACE_ENV, WorkspacePriority, apply_priority,
};
use crate::usage_pass::server_pid;

/// How long a `taskpolicy` call may run (`LOCAL_CALL_TIMEOUT_MS`).
const CALL_LIMIT: Duration = Duration::from_secs(5);

/// How long a workspace's removal mark hides it before its worker has written a pid.
const REMOVING_GRACE_MS: u64 = 30_000;

fn pid_of(pid: u32) -> Option<Pid> {
    i32::try_from(pid).ok().and_then(Pid::from_raw)
}

/// Renice every thread of `pids`; a process that exited mid-pass fails for its own threads only.
pub fn renice_threads(procs: &Procs, nice: i32, pids: &[u32]) {
    for tid in pids
        .iter()
        .flat_map(|item| procs.thread_ids(*item))
        .filter_map(pid_of)
    {
        if let Err(err) = setpriority_process(Some(tid), nice) {
            tracing::debug!(tid = tid.as_raw_pid(), error = %err, "renice refused");
        }
    }
}

/// Run `cmd` with no stdio and kill it after `CALL_LIMIT`.
fn run_bounded(program: &str, args: &[String]) {
    let spawned = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(err) => {
            tracing::debug!(program, error = %err, "could not start");
            return;
        }
    };
    crate::job_record::count_child();
    if wait_within(&mut child, CALL_LIMIT).is_none() {
        tracing::debug!(program, "stopped: over the call limit or unreadable");
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |item| {
            u64::try_from(item.as_millis()).unwrap_or(u64::MAX)
        })
}

fn report_path(meta: &Path) -> PathBuf {
    meta.join("cpu-priority.json")
}

/// The last pass's report keeping only well-formed workspace entries; empty when the file is missing or unreadable.
#[must_use]
pub fn read_report(meta: &Path) -> PriorityReport {
    let parsed = fs::read_to_string(report_path(meta))
        .ok()
        .and_then(|time| serde_json::from_str::<Value>(&time).ok())
        .and_then(|value| {
            let at = value.get("at")?.as_u64()?;
            let workspaces = value
                .get("workspaces")?
                .as_object()?
                .iter()
                .filter_map(|(ws, item)| {
                    serde_json::from_value::<WorkspacePriority>(item.clone())
                        .ok()
                        .map(|item| (ws.clone(), item))
                })
                .collect();
            Some(PriorityReport { at, workspaces })
        });
    parsed.unwrap_or_default()
}

fn write_report(meta: &Path, report: &PriorityReport) -> std::io::Result<()> {
    let file = report_path(meta);
    let text = format!("{}\n", serde_json::to_string(report)?);
    ob_fs::write_atomic(&file, text.as_bytes()).map_err(Into::into)
}

/// Whether the removal mark still hides the workspace: a live worker, or a mark inside its grace.
fn removing(item: &Value, now: u64) -> bool {
    let Some(mark) = item
        .get("removing")
        .filter(|entry| !entry.is_null() && entry.as_bool() != Some(false))
    else {
        return false;
    };
    if let Some(pid) = mark.get("pid").and_then(Value::as_u64) {
        return u32::try_from(pid).is_ok_and(pid_alive);
    }
    mark.get("since")
        .and_then(Value::as_str)
        .and_then(ob_gh::parse_utc)
        .is_some_and(|since| i128::from(now) - i128::from(since) < i128::from(REMOVING_GRACE_MS))
}

/// Each workspace that is neither iceboxed nor being removed, with its class. One whose class is not known yet gets no
/// target: a guessed class could renice it past what a later pass can undo.
fn live_classes(meta: &Path, now: u64) -> Vec<(String, String)> {
    let state: Option<Value> = fs::read_to_string(meta.join("state.json"))
        .ok()
        .and_then(|time| serde_json::from_str(&time).ok());
    let Some(workspaces) = state
        .as_ref()
        .and_then(|text| text.get("workspaces"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    workspaces
        .iter()
        .filter(|(_, item)| item.get("iceboxed").is_none() && !removing(item, now))
        .filter_map(|(ws, _)| {
            let priority = fs::read_to_string(meta.join("top").join(format!("{ws}.json"))).ok()?;
            let name = serde_json::from_str::<Value>(&priority)
                .ok()?
                .get("priority")?
                .as_str()?
                .to_owned();
            (!name.is_empty()).then(|| (ws.clone(), name))
        })
        .collect()
}

pub(crate) fn pid_file(meta: &Path, stem: &str) -> Option<u32> {
    fs::read_to_string(meta.join(format!("{stem}.pid")))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// The real effects of one pass.
#[derive(Debug)]
#[expect(
    clippy::partial_pub_fields,
    reason = "private fields hold state the other fields must not outrun"
)]
pub struct SystemPriority<'c> {
    pub root: PathBuf,
    pub meta: PathBuf,
    procs: Procs,
    rt: Handle,
    config: Value,
    classes: Vec<PriorityClass>,
    /// Kept by the caller between passes, so each process's environment is read once.
    cache: &'c Mutex<ProcCache>,
    /// The usage pass's scan of this tick, when there was one: the same processes without a second `/proc` read.
    shared: Option<Vec<EnvProc>>,
}

/// The priority pass's view of a usage scan; none when a process lacks its `stat` fields (the `ps` path).
#[must_use]
pub(crate) fn env_procs_of(procs: &[ProcInfo]) -> Option<Vec<EnvProc>> {
    procs
        .iter()
        .map(|pred| {
            let (state, nice) = pred.proc_state.clone()?;
            Some(EnvProc {
                pid: pred.pid,
                ppid: pred.ppid,
                comm: pred.comm.clone(),
                state,
                nice,
                env: pred.env.get(WORKSPACE_ENV).cloned(),
            })
        })
        .collect()
}

impl<'c> SystemPriority<'c> {
    /// Reads the root config once; an unreadable one fails the pass, so a half-written `config.yml` renices nothing.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the root `config.yml` cannot be read.
    pub fn new(
        root: &Path,
        meta: &Path,
        rt: &Handle,
        cache: &'c Mutex<ProcCache>,
        shared: Option<Vec<EnvProc>>,
    ) -> Result<Self, PassError> {
        let layers = ob_config::load_root_layers(&root.join("config.yml"))
            .map_err(|err| format!("could not read config.yml: {err}"))?;
        Ok(Self {
            root: root.to_path_buf(),
            meta: meta.to_path_buf(),
            procs: Procs::system(),
            rt: rt.clone(),
            config: layers.to_json().clone(),
            classes: PriorityClass::from_config(layers.check_classes()),
            cache,
            shared,
        })
    }
}

impl PriorityConfig for SystemPriority<'_> {
    fn enabled(&self) -> bool {
        self.config
            .get("cpuPriority")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    fn classes(&self) -> Vec<(String, String)> {
        live_classes(&self.meta, now_ms())
    }

    fn priority_classes(&self) -> Vec<PriorityClass> {
        self.classes.clone()
    }

    fn policy(&self) -> BackgroundPolicy {
        if cfg!(target_os = "macos") {
            BackgroundPolicy::Darwin
        } else {
            BackgroundPolicy::None
        }
    }

    fn now(&self) -> u64 {
        now_ms()
    }
}

impl PriorityProcs for SystemPriority<'_> {
    fn procs(&self) -> Option<Vec<EnvProc>> {
        if let Some(shared) = &self.shared {
            return Some(shared.clone());
        }
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        self.rt
            .block_on(self.procs.list_env_procs_cached(WORKSPACE_ENV, &mut cache))
    }

    /// The server (obd's own pid file and the TS server behind it): the multiplexers are found from the process list.
    fn extra_protected(&self) -> Vec<u32> {
        [server_pid(&self.meta), pid_file(&self.meta, "server-ts")]
            .into_iter()
            .flatten()
            .filter(|item| *item > 1 && pid_alive(*item))
            .collect()
    }

    fn previous(&self) -> PriorityReport {
        read_report(&self.meta)
    }
}

impl PriorityEffects for SystemPriority<'_> {
    fn renice(&mut self, nice: i32, pids: &[u32]) {
        renice_threads(&self.procs, nice, pids);
    }

    fn background(&mut self, pid: u32, on: bool) {
        let flag = if on { "-b" } else { "-B" };
        run_bounded(
            "taskpolicy",
            &[flag.to_owned(), "-p".to_owned(), pid.to_string()],
        );
    }

    fn write(&mut self, report: &PriorityReport) {
        if let Err(err) = write_report(&self.meta, report) {
            tracing::warn!(error = %err, "could not write cpu-priority.json");
        }
    }
}

/// One priority pass.
///
/// # Errors
///
/// Returns `Err` when the root config cannot be read or the process list cannot be made.
pub fn run(
    root: &Path,
    meta: &Path,
    rt: &Handle,
    cache: &Mutex<ProcCache>,
    shared: Option<&[ProcInfo]>,
) -> Result<(), PassError> {
    let mut deps = SystemPriority::new(root, meta, rt, cache, shared.and_then(env_procs_of))?;
    apply_priority(&mut deps)
        .map(|_| ())
        .ok_or_else(|| "could not list processes".into())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "a failing setup should panic with its message"
    )]

    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_report_round_trips_and_a_bad_entry_is_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let good = WorkspacePriority {
            class_name: "low".to_owned(),
            nice: 9,
            background: true,
            procs: 2,
            stuck: 0,
            background_pids: vec![4, 5],
        };
        let report = PriorityReport {
            at: 7,
            workspaces: std::iter::once(("a".to_owned(), good)).collect(),
        };
        write_report(tmp.path(), &report).unwrap();
        assert_eq!(read_report(tmp.path()), report);

        fs::write(
            report_path(tmp.path()),
            r#"{"at":8,"workspaces":{"a":{"class":"low","nice":9,"background":true,"procs":2,"stuck":0,"backgroundPids":[4,5]},"b":{"class":1}}}"#,
        )
        .unwrap();
        assert_eq!(read_report(tmp.path()).workspaces.len(), 1);
        fs::write(report_path(tmp.path()), "nope").unwrap();
        assert_eq!(read_report(tmp.path()), PriorityReport::default());
    }

    #[test]
    fn only_live_workspaces_with_a_known_class_get_a_target() {
        let tmp = tempfile::tempdir().unwrap();
        let meta = tmp.path();
        fs::create_dir_all(meta.join("top")).unwrap();
        fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{"live":{},"ice":{"iceboxed":{"since":"x"}},"gone":{"removing":{"since":"2100-01-01T00:00:00Z"}},"new":{},"blank":{}}}"#,
        )
        .unwrap();
        for (ws, cache) in [
            ("live", r#"{"priority":"low"}"#),
            ("ice", r#"{"priority":"low"}"#),
            ("gone", r#"{"priority":"low"}"#),
            ("blank", r#"{"priority":""}"#),
        ] {
            fs::write(meta.join("top").join(format!("{ws}.json")), cache).unwrap();
        }
        let now = 4_102_444_800_000;
        assert_eq!(
            live_classes(meta, now),
            [("live".to_owned(), "low".to_owned())]
        );
    }
}
