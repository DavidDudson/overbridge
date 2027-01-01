//! The shell of the priority pass.
//!
//! The process list with each process's `OVERBRIDGE_NAME`, renice per thread, macOS `taskpolicy`,
//! the workspaces' classes from state and their top caches. The decisions
//! are in `priority`.

use crate::pass;
use ob_shellview::Vocabulary;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_automation::Note;
use ob_proc::model::{EnvProc, ProcInfo};
use ob_proc::{ProcCache, Procs};
use ob_proto::state_view::{self, Record, StateError, Workspaces};
use ob_spawn::wait_within;
use rustix::process::{Pid, setpriority_process};
use serde_json::{Value, json};

use crate::pressure_state::{patch_doc, read_doc};
use tokio::runtime::Handle;

use crate::priority::{self, BackgroundPolicy, WORKSPACE_ENV};
use crate::tops::TopData;
use crate::usage_pass::server_pid;
use ob_fs::liveness::pid_alive;

/// How long a `taskpolicy` call may run.
const CALL_LIMIT: Duration = Duration::from_secs(5);

/// How long a workspace's removal mark hides it before its worker has written a pid.
const REMOVING_GRACE_MS: u64 = 30_000;

fn pid_of(pid: u32) -> Option<Pid> {
    i32::try_from(pid).ok().and_then(Pid::from_raw)
}

/// A process that exited mid-pass fails for its own threads only.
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

fn spawn_quiet(program: &str, args: &[String]) -> std::io::Result<std::process::Child> {
    ob_meter::count_spawn(program, [""; 0]);
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

/// No stdio; killed after `CALL_LIMIT`.
fn run_bounded(program: &str, args: &[String]) {
    match spawn_quiet(program, args) {
        Ok(mut child) => wait_bounded(program, &mut child),
        Err(err) => tracing::debug!(program, error = %err, "could not start"),
    }
}

fn wait_bounded(program: &str, child: &mut std::process::Child) {
    if wait_within(child, CALL_LIMIT).is_none() {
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

fn legacy_report_path(meta: &Path) -> PathBuf {
    meta.join("cpu-priority.json")
}

fn legacy_background(meta: &Path) -> Option<Value> {
    let text = fs::read_to_string(legacy_report_path(meta)).ok()?;
    let report = serde_json::from_str::<Value>(&text).ok()?;
    let held = report
        .get("workspaces")?
        .as_object()?
        .iter()
        .filter_map(|(ws, item)| Some((ws.clone(), item.get("backgroundPids")?.clone())))
        .collect();

    Some(Value::Object(held))
}

fn read_background(meta: &Path) -> priority::Report {
    let held = read_doc(meta)
        .remove("background")
        .or_else(|| legacy_background(meta));
    let workspaces = held
        .as_ref()
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(ws, pids)| {
            let background_pids: Vec<u32> = serde_json::from_value(pids.clone()).ok()?;
            let entry = priority::Workspace {
                class_name: String::new(),
                nice: 0,
                background: !background_pids.is_empty(),
                procs: 0,
                stuck: 0,
                background_pids,
            };

            Some((ws.clone(), entry))
        })
        .collect();

    priority::Report { at: 0, workspaces }
}

fn write_background(meta: &Path, report: &priority::Report) -> std::io::Result<()> {
    let held = report
        .workspaces
        .iter()
        .filter(|(_, item)| !item.background_pids.is_empty())
        .map(|(ws, item)| (ws.clone(), json!(item.background_pids)))
        .collect();

    patch_doc(meta, |doc| {
        doc.insert("background".to_owned(), Value::Object(held));
    })?;
    match fs::remove_file(legacy_report_path(meta)) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Whether the removal mark still hides the workspace: a live worker, or a mark inside its grace.
fn removing(record: Record<'_>, now: u64) -> bool {
    let Some(mark) = record
        .fields()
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
        .and_then(ob_time::parse_utc)
        .is_some_and(|since| now.saturating_sub(since) < REMOVING_GRACE_MS)
}

/// Each workspace that is neither iceboxed nor being removed, with its class. One whose class is
/// not known yet gets no target: a guessed class could renice it past what a later pass can undo.
/// One whose record is damaged gets none either: it may be iceboxed.
fn live_classes(
    meta: &Path,
    tops: &dyn TopData,
    now: u64,
) -> Result<Vec<(String, String, u32, u32)>, StateError> {
    let armadas = ob_fs::armada_priority::read(meta);
    let Some(state) = state_view::read(fs::read_to_string(meta.join("state.json")))? else {
        return Ok(Vec::new());
    };
    let all = Workspaces::of(&state)?;

    Ok(all
        .fields()
        .keys()
        .filter_map(|ws| {
            all.record(ws)
                .inspect_err(|err| tracing::warn!(error = %err, "priority: no target"))
                .ok()
                .flatten()
        })
        .filter(|record| !record.has("iceboxed") && !removing(*record, now))
        .filter_map(|record| {
            let ws = record.name();
            let name = tops.top(ws)?.get("priority")?.as_str()?.to_owned();
            (!name.is_empty()).then(|| {
                let behind = ob_fs::closeness::of_workspace(meta, ws);

                (ws.to_owned(), name, armadas.of_workspace(ws), behind)
            })
        })
        .collect())
}

pub(crate) fn pid_file(meta: &Path, stem: &str) -> Option<u32> {
    fs::read_to_string(meta.join(format!("{stem}.pid")))
        .ok()?
        .trim()
        .parse()
        .ok()
}

static NO_TOPS: BTreeMap<String, Arc<Value>> = BTreeMap::new();

#[derive(Debug)]
pub struct SystemPriority<'c> {
    meta: PathBuf,
    procs: Procs,
    rt: Handle,
    config: Value,
    classes: Vec<priority::Class>,
    /// Kept by the caller between passes, so each process's environment is read once.
    cache: &'c Mutex<ProcCache>,
    /// The usage pass's scan of this tick, when there was one: the same processes without a second
    /// `/proc` read.
    shared: Option<Vec<EnvProc>>,
    tops: &'c dyn TopData,
}

/// None when a process lacks its `stat` fields (the `ps` path).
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
    /// Reads the root config once; an unreadable one fails the pass, so a half-written `config.yml`
    /// renices nothing.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the root `config.yml` cannot be read.
    pub fn new(
        (root, vocabulary): (&Path, Vocabulary),
        meta: &Path,
        rt: &Handle,
        cache: &'c Mutex<ProcCache>,
        shared: Option<Vec<EnvProc>>,
    ) -> Result<Self, pass::Failure> {
        let layers = ob_config::load_root_layers(&root.join("config.yml"), vocabulary)
            .map_err(|err| format!("could not read config.yml: {err}"))?;
        Ok(Self {
            meta: meta.to_path_buf(),
            procs: Procs::system(),
            rt: rt.clone(),
            config: layers.to_json().clone(),
            classes: priority::Class::from_config(layers.check_classes()),
            cache,
            shared,
            tops: &NO_TOPS,
        })
    }

    #[must_use]
    pub fn holding(mut self, tops: &'c dyn TopData) -> Self {
        self.tops = tops;
        self
    }
}

impl priority::Config for SystemPriority<'_> {
    fn enabled(&self) -> bool {
        self.config
            .get("cpuPriority")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    fn classes(&self) -> Vec<(String, String, u32, u32)> {
        live_classes(&self.meta, self.tops, now_ms()).unwrap_or_else(|err| {
            tracing::warn!(error = %err, "priority: no workspace gets a target");
            Vec::new()
        })
    }

    fn priority_classes(&self) -> Vec<priority::Class> {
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

impl priority::Procs for SystemPriority<'_> {
    fn procs(&self) -> Option<Vec<EnvProc>> {
        if let Some(shared) = &self.shared {
            return Some(shared.clone());
        }
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        self.rt
            .block_on(self.procs.list_env_procs_cached(WORKSPACE_ENV, &mut cache))
    }

    /// The server (obd's own pid file and the TS server behind it): the multiplexers are found from
    /// the process list.
    fn extra_protected(&self) -> Vec<u32> {
        [server_pid(&self.meta), pid_file(&self.meta, "server-ts")]
            .into_iter()
            .flatten()
            .filter(|item| *item > 1 && pid_alive(*item))
            .collect()
    }

    fn previous(&self) -> priority::Report {
        read_background(&self.meta)
    }
}

impl priority::Effects for SystemPriority<'_> {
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

    fn noted(&mut self, plan: &priority::Plan) {
        let log = ob_automation::root_log(self.meta.parent().unwrap_or(&self.meta), &self.meta);

        journal(&log, plan);
    }

    fn write(&mut self, report: &priority::Report) {
        if let Err(err) = write_background(&self.meta, report) {
            tracing::warn!(error = %err, "could not write reclaim.json");
        }
    }
}

/// What one pass moved, as automation log entries.
fn journal(log: &ob_automation::Log, plan: &priority::Plan) {
    let what = ("priority", "renice");

    for moved in &plan.moved {
        let why = format!(
            "{} process{} moved to class {} (nice {})",
            moved.count,
            if moved.count == 1 { "" } else { "es" },
            moved.class_name,
            moved.nice
        );
        log.note(&Note::done(what, &why).ws(&moved.ws));
    }
    if plan.restored > 0 {
        let why = "no class applies to them any more";
        log.note(&Note::done(("priority", "restore"), why));
    }
    let reniced: usize = plan.renice.iter().map(|(_, pids)| pids.len()).sum();
    let own: usize = plan.moved.iter().map(|moved| moved.reniced).sum();

    if reniced > own {
        log.note(&Note::done(
            what,
            "overbridge's own processes moved to their tier",
        ));
    } else if plan.moved.is_empty() && plan.restored == 0 {
        log.note(&Note::idle(
            ("priority", "scan"),
            "every process is at its class",
        ));
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Seen<'a> {
    pub shared: Option<&'a [ProcInfo]>,
    pub tops: &'a dyn TopData,
    pub vocabulary: Vocabulary,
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
    seen: Seen<'_>,
) -> Result<priority::Report, pass::Failure> {
    let mut deps = SystemPriority::new(
        (root, seen.vocabulary),
        meta,
        rt,
        cache,
        seen.shared.and_then(env_procs_of),
    )?
    .holding(seen.tops);
    priority::apply(&mut deps).ok_or_else(|| "could not list processes".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_renice_is_logged_per_workspace_and_a_still_pass_logs_its_scan() {
        let tmp = tempfile::tempdir().unwrap();
        let log = ob_automation::root_log(tmp.path(), tmp.path());
        let still = priority::Plan {
            moved: Vec::new(),
            restored: 0,
            renice: Vec::new(),
            to_background: Vec::new(),
            to_foreground: Vec::new(),
            report: priority::Report::default(),
        };
        journal(
            &log,
            &priority::Plan {
                moved: vec![priority::Moved {
                    ws: "w1".to_owned(),
                    count: 1,
                    reniced: 1,
                    class_name: "low".to_owned(),
                    nice: 10,
                }],
                renice: vec![(10, vec![7])],
                ..still.clone()
            },
        );
        journal(&log, &still);

        let mut found: Vec<_> = log
            .page(&ob_automation::Query::default())
            .entries
            .into_iter()
            .map(|entry| (entry.reason, entry.workspace))
            .collect();

        found.sort();

        assert_eq!(
            found,
            [
                (
                    "1 process moved to class low (nice 10)".to_owned(),
                    Some("w1".to_owned())
                ),
                ("every process is at its class".to_owned(), None),
            ]
        );
    }

    #[test]
    fn background_pids_survive_a_restart_and_the_old_file_is_read_once() {
        let tmp = tempfile::tempdir().unwrap();
        let meta = tmp.path();
        fs::write(
            legacy_report_path(meta),
            r#"{"at":8,"workspaces":{"a":{"backgroundPids":[4,5]},"b":{"backgroundPids":[]}}}"#,
        )
        .unwrap();
        let old = read_background(meta);
        assert_eq!(old.workspaces["a"].background_pids, [4, 5]);

        write_background(meta, &old).unwrap();

        assert!(!legacy_report_path(meta).exists());
        assert_eq!(
            read_doc(meta)["background"],
            serde_json::json!({ "a": [4, 5] })
        );
    }

    #[test]
    fn only_live_workspaces_with_a_known_class_get_a_target() {
        let tmp = tempfile::tempdir().unwrap();
        let meta = tmp.path();
        let mut tops = BTreeMap::new();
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
            tops.insert(
                ws.to_owned(),
                Arc::new(serde_json::from_str(cache).unwrap()),
            );
        }
        let now = 4_102_444_800_000;
        assert_eq!(
            live_classes(meta, &tops, now).unwrap(),
            [("live".to_owned(), "low".to_owned(), 2, 6)]
        );
    }

    #[test]
    fn a_damaged_record_gets_no_target_and_a_damaged_state_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let meta = tmp.path();
        let cache: Value = serde_json::from_str(r#"{"priority":"low"}"#).unwrap();
        let tops: BTreeMap<_, _> = ["bad", "good"]
            .map(|ws| (ws.to_owned(), Arc::new(cache.clone())))
            .into();
        let classes = |state: &str| {
            fs::write(meta.join("state.json"), state).unwrap();
            live_classes(meta, &tops, 0)
                .map(|found| found.into_iter().map(|item| item.0).collect::<Vec<_>>())
                .map_err(|err| err.to_string())
        };

        assert_eq!(
            classes(r#"{"workspaces":{"bad":5,"good":{}}}"#),
            Ok(vec!["good".to_owned()])
        );
        assert_eq!(
            classes("[]"),
            Err("state.json: expected a mapping, got an array".to_owned())
        );
    }
}
