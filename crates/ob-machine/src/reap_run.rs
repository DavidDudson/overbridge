//! The shell of the reap pass: signals, folder moves, `reap-pending.json` and `reap.log`. The
//! decisions are in `reap`.

use crate::pass;
use ob_shellview::Vocabulary;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_proc::model::ProcInfo;
use ob_proto::state_view::{self, StateError, Workspaces};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::Value;
use tokio::runtime::Handle;

use crate::priority_run::pid_file;
use crate::reap::{
    self, REAPED_KEEP_MS, TERM_GRACE_MS, TmpFile, dead_tmp_files, log_lines, reap, tmp_pid,
};
use ob_automation::{Log, Note};
use ob_fs::liveness::pid_alive;

use crate::reclaim_run::iso;
use crate::usage_pass::server_pid;

/// The generated folders of a workspace (`.agents` too, which workspaces made for agy still hold).
const GENERATED: [&str; 2] = [".claude", ".agents"];

fn is_dir(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|item| item.is_dir())
}

fn is_missing(err: &std::io::Error) -> bool {
    // no ErrorKind for ENOTDIR is stable on every Rust we build with, so ask the errno
    err.kind() == ErrorKind::NotFound || err.raw_os_error() == Some(20)
}

/// Whether `path` exists; one that cannot be checked (EACCES) counts as there, unlike
/// `Path::exists`.
fn present(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(_) => true,
        Err(err) => !is_missing(&err),
    }
}

/// Whether `dir` holds a workspace: overbridge's generated folders, or a child with a `.git` (a
/// worktree). This reads no bare repo, so a pass stays cheap. A folder it cannot read counts as
/// holding one.
#[must_use]
pub fn holds_workspace(dir: &Path) -> bool {
    if GENERATED.iter().any(|guard| is_dir(&dir.join(guard))) {
        return true;
    }
    match fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .any(|err| present(&err.path().join(".git"))),
        Err(err) => !is_missing(&err),
    }
}

/// Every workspace `state.json` lists. A missing file is an empty state.
///
/// # Errors
/// The file is damaged.
pub fn read_known(meta: &Path) -> Result<HashSet<String>, StateError> {
    let Some(state) = state_view::read(fs::read_to_string(meta.join("state.json")))? else {
        return Ok(HashSet::new());
    };

    Ok(Workspaces::of(&state)?.fields().keys().cloned().collect())
}

fn signal(pid: u32, sig: Signal) {
    let Some(target) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    // gone already, or not ours
    if let Err(err) = kill_process(target, sig) {
        tracing::debug!(pid, error = %err, "signal not delivered");
    }
}

/// SIGTERM, then SIGKILL whatever is left after the grace.
pub fn terminate(rt: &Handle, pids: &[u32], grace: Duration) {
    for pid in pids {
        signal(*pid, Signal::TERM);
    }
    let start = std::time::Instant::now();
    while start.elapsed() < grace && pids.iter().any(|item| pid_alive(*item)) {
        // the sleep is made inside the runtime: building it outside panics with no reactor
        rt.block_on(async { tokio::time::sleep(Duration::from_millis(100)).await });
    }
    for pid in pids.iter().filter(|item| pid_alive(**item)) {
        signal(*pid, Signal::KILL);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |item| {
            u64::try_from(item.as_millis()).unwrap_or(u64::MAX)
        })
}

#[derive(Debug)]
pub struct SystemReap {
    pub root: PathBuf,
    pub meta: PathBuf,
    pub rt: Handle,
}

impl SystemReap {
    fn reaped(&self) -> PathBuf {
        self.meta.join("reaped")
    }

    fn pending_file(&self) -> PathBuf {
        self.meta.join("reap-pending.json")
    }
}

impl reap::Read for SystemReap {
    fn known(&self) -> Option<HashSet<String>> {
        read_known(&self.meta)
            .inspect_err(|err| tracing::warn!(error = %err, "reap: every process left alone"))
            .ok()
    }

    fn holds_workspace(&self, ws: &str) -> bool {
        holds_workspace(&self.root.join(ws))
    }

    fn folder_exists(&self, ws: &str) -> bool {
        self.root.join(ws).exists()
    }

    fn pending(&self) -> Vec<String> {
        fs::read_to_string(self.pending_file())
            .ok()
            .and_then(|time| serde_json::from_str::<Vec<Value>>(&time).ok())
            .map_or_else(Vec::new, |value| {
                value
                    .into_iter()
                    .filter_map(|text| text.as_str().map(str::to_owned))
                    .collect()
            })
    }
}

impl reap::Effects for SystemReap {
    /// Moved, not deleted, so a wrong call can be undone for `REAPED_KEEP_MS`.
    fn remove_folder(&mut self, ws: &str) -> Result<(), pass::Failure> {
        fs::create_dir_all(self.reaped()).map_err(|err| err.to_string())?;
        ob_fs::move_path(
            &self.root.join(ws),
            &self.reaped().join(format!("{ws}-{}", now_ms())),
        )
        .map_err(|err| pass::Failure::from(err.to_string()))
    }

    /// A folder that cannot be deleted waits for the next pass.
    fn prune(&mut self) {
        let Ok(entries) = fs::read_dir(self.reaped()) else {
            return;
        };
        let now = now_ms();
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let moved_at: Option<u64> = name
                .rsplit_once('-')
                .and_then(|(_, count)| count.parse().ok());
            if moved_at.is_some_and(|at| now.saturating_sub(at) > REAPED_KEEP_MS)
                && let Err(err) = fs::remove_dir_all(entry.path())
            {
                tracing::debug!(error = %err, "could not delete a reaped folder yet");
            }
        }
    }

    fn set_pending(&mut self, ws: &[String]) {
        let file = self.pending_file();
        if ws.is_empty() && !file.exists() {
            return;
        }
        let text = serde_json::to_string(ws).unwrap_or_else(|_| "[]".to_owned());
        if let Err(err) = fs::write(&file, format!("{text}\n")) {
            tracing::warn!(error = %err, "could not write reap-pending.json");
        }
    }

    fn kill(&mut self, pids: &[u32]) {
        terminate(&self.rt, pids, Duration::from_millis(TERM_GRACE_MS));
    }
}

/// One line per thing a pass stopped, so a process that vanished shows who ended it.
fn record(meta: &Path, lines: &[String]) {
    for line in lines {
        let stamp = iso(ob_history::num::to_f64(now_ms()));
        let written = OpenOptions::new()
            .create(true)
            .append(true)
            .open(meta.join("reap.log"))
            .and_then(|mut file| file.write_all(format!("{stamp} {line}\n").as_bytes()));
        if let Err(err) = written {
            tracing::debug!(error = %err, "could not write reap.log");
        }
    }
}

/// Deletes the dead writers' temp files under `dir`; returns the names it removed.
pub fn sweep_dead_tmp(dir: &Path, alive: &dyn Fn(u32) -> bool, now: f64) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let files: Vec<TmpFile> = entries
        .filter_map(Result::ok)
        .filter_map(|err| {
            let name = err.file_name().to_string_lossy().into_owned();
            let modified = err.metadata().ok()?.modified().ok()?;
            let ms = modified.duration_since(UNIX_EPOCH).ok()?.as_secs_f64() * 1000.0;
            tmp_pid(&name).map(|_| TmpFile { name, mtime_ms: ms })
        })
        .collect();
    let dead = dead_tmp_files(&files, alive, now);
    for name in &dead {
        if let Err(err) = fs::remove_file(dir.join(name)) {
            tracing::debug!(error = %err, "could not remove a dead temp file");
        }
    }
    dead
}

/// Whether the root config leaves the reap pass on (`reap: false` turns it off).
///
/// # Errors
///
/// Returns `Err` when the root config cannot be read.
pub fn enabled(root: &Path, vocabulary: Vocabulary) -> Result<bool, pass::Failure> {
    let layers = ob_config::load_root_layers(&root.join("config.yml"), vocabulary)
        .map_err(|err| err.to_string())?;
    Ok(layers
        .to_json()
        .get("reap")
        .and_then(Value::as_bool)
        .unwrap_or(true))
}

/// Leaves out the servers obd fronts and their descendants: they inherit the workspace name of the
/// shell that launched obd, so a removed workspace would make them look like its orphans.
fn without_servers(procs: &[ProcInfo], meta: &Path) -> Vec<ProcInfo> {
    let mut drop: HashSet<u32> = [server_pid(meta), pid_file(meta, "server-ts")]
        .into_iter()
        .flatten()
        .filter(|item| *item > 1)
        .collect();
    loop {
        let children: Vec<u32> = procs
            .iter()
            .filter(|item| drop.contains(&item.ppid) && !drop.contains(&item.pid))
            .map(|item| item.pid)
            .collect();
        if children.is_empty() {
            break;
        }
        drop.extend(children);
    }
    procs
        .iter()
        .filter(|item| !drop.contains(&item.pid))
        .cloned()
        .collect()
}

/// One reap pass over the shared process list.
///
/// # Errors
///
/// Returns `Err` when the root config cannot be read.
pub fn run(
    root: &Path,
    meta: &Path,
    rt: &Handle,
    procs: &[ProcInfo],
    vocabulary: Vocabulary,
) -> Result<(), pass::Failure> {
    if enabled(root, vocabulary)? {
        let _report = run_reported(root, meta, rt, procs, false);
    }

    Ok(())
}

/// Where a pass moves the folder of a gone workspace.
#[must_use]
pub fn reaped_dir(meta: &Path) -> PathBuf {
    meta.join("reaped")
}

const fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "es" }
}

/// What a pass found, one line each; `reaped` is where a husk's folder goes.
#[must_use]
pub fn format_report(report: &reap::Report, dry_run: bool, reaped: &str) -> String {
    let kill = if dry_run { "would kill" } else { "killed" };
    let mv = if dry_run { "would move" } else { "moved" };
    let lines: Vec<String> = report
        .orphans
        .iter()
        .map(|orphan| {
            let pids: Vec<String> = orphan.pids.iter().map(u32::to_string).collect();

            format!(
                "{kill} {} process{} of gone workspace {} ({})",
                orphan.pids.len(),
                plural(orphan.pids.len()),
                orphan.ws,
                pids.join(", ")
            )
        })
        .chain(report.husks.iter().map(|ws| {
            format!("{mv} the folder of gone workspace {ws}, which held no workspace, to {reaped}")
        }))
        .chain(report.failed.iter().map(|failed| {
            format!(
                "could not move the folder of gone workspace {}: {}",
                failed.ws, failed.error
            )
        }))
        .collect();

    if lines.is_empty() {
        "nothing to reap".to_owned()
    } else {
        lines.join("\n")
    }
}

/// The pass, as automation log entries.
fn journal(log: &Log, report: &reap::Report) {
    for orphan in &report.orphans {
        let why = format!(
            "{} process{} of a gone workspace",
            orphan.pids.len(),
            plural(orphan.pids.len())
        );
        log.note(&Note::done(("reap", "kill"), &why).ws(&orphan.ws));
    }
    for ws in &report.husks {
        let why = "its workspace is gone and the folder held none";
        log.note(&Note::done(("reap", "move-folder"), why).ws(ws));
    }
    for failed in &report.failed {
        log.note(&Note::idle(("reap", "move-folder"), &failed.error).ws(&failed.ws));
    }
    if report.orphans.is_empty() && report.husks.is_empty() && report.failed.is_empty() {
        log.note(&Note::idle(("reap", "scan"), "nothing to reap"));
    }
}

/// One reap over `procs` whether or not the root config leaves the pass on: kill, move aside, log
/// and sweep. A dry run stops nothing and writes nothing.
#[must_use]
pub fn run_reported(
    root: &Path,
    meta: &Path,
    rt: &Handle,
    procs: &[ProcInfo],
    dry_run: bool,
) -> reap::Report {
    let mut deps = SystemReap {
        root: root.to_path_buf(),
        meta: meta.to_path_buf(),
        rt: rt.clone(),
    };
    let procs = without_servers(procs, meta);
    let report = reap(
        &reap::Input {
            procs: &procs,
            root: &root.to_string_lossy(),
            self_pid: std::process::id(),
            dry_run,
        },
        &mut deps,
    );

    if !dry_run {
        record(
            meta,
            &log_lines(&report, &reaped_dir(meta).to_string_lossy()),
        );
        journal(&ob_automation::root_log(root, meta), &report);
        // a hook killed at its timeout between write and rename leaves its temp file behind
        sweep_dead_tmp(
            &meta.join("agent"),
            &pid_alive,
            ob_history::num::to_f64(now_ms()),
        );
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reap::{Effects as _, Read as _};
    use pretty_assertions::assert_eq;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
    }

    #[test]
    fn a_pass_logs_each_action_and_an_empty_one_logs_its_scan() {
        let root = tempfile::tempdir().unwrap();
        let log = ob_automation::root_log(root.path(), root.path());
        let empty = reap::Report {
            orphans: Vec::new(),
            husks: Vec::new(),
            failed: Vec::new(),
        };
        journal(&log, &empty);
        journal(
            &log,
            &reap::Report {
                husks: vec!["w1".to_owned()],
                ..empty
            },
        );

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
                    "its workspace is gone and the folder held none".to_owned(),
                    Some("w1".to_owned())
                ),
                ("nothing to reap".to_owned(), None),
            ]
        );
    }

    #[test]
    fn a_folder_with_a_worktree_or_generated_dir_holds_a_workspace() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("worktree/repo/.git")).unwrap();
        fs::create_dir_all(root.join("generated/.claude")).unwrap();
        fs::create_dir_all(root.join("agents/.agents")).unwrap();
        fs::create_dir_all(root.join("husk/stray")).unwrap();
        fs::write(root.join("file"), "x").unwrap();

        let held = |name: &str| holds_workspace(&root.join(name));
        assert_eq!(
            [
                held("worktree"),
                held("generated"),
                held("agents"),
                held("husk"),
                held("missing"),
                held("file")
            ],
            [true, true, true, false, false, false]
        );
    }

    #[test]
    fn the_known_set_is_every_workspace_of_the_state() {
        let tmp = tempfile::tempdir().unwrap();
        let meta = tmp.path();
        assert_eq!(read_known(meta).unwrap(), HashSet::new());
        fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{"a":{},"b":5}}"#,
        )
        .unwrap();
        assert_eq!(
            read_known(meta).unwrap(),
            ["a", "b"]
                .map(str::to_owned)
                .into_iter()
                .collect::<HashSet<_>>()
        );
    }

    #[test]
    fn a_damaged_state_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let meta = tmp.path();
        for (bad, want) in [
            ("not json", "state.json: expected ident at line 1 column 2"),
            (
                r#"{"workspaces":[]}"#,
                "state.json: workspaces is an array, not a mapping",
            ),
            ("[]", "state.json: expected a mapping, got an array"),
        ] {
            fs::write(meta.join("state.json"), bad).unwrap();
            assert_eq!(
                read_known(meta).map_err(|err| err.to_string()),
                Err(want.to_owned()),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_husk_moves_aside_and_an_old_one_is_pruned() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, meta) = (tmp.path().join("root"), tmp.path().join("meta"));
        fs::create_dir_all(root.join("gone")).unwrap();
        fs::create_dir_all(meta.join("reaped/old-1")).unwrap();
        fs::create_dir_all(meta.join("reaped/fresh-9999999999999")).unwrap();
        let runtime = rt();
        let mut deps = SystemReap {
            root: root.clone(),
            meta: meta.clone(),
            rt: runtime.handle().clone(),
        };

        deps.remove_folder("gone").unwrap();
        deps.prune();

        assert!(!root.join("gone").exists());
        let kept: Vec<String> = fs::read_dir(meta.join("reaped"))
            .unwrap()
            .map(|err| err.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert!(kept.iter().any(|key| key.starts_with("gone-")));
        assert!(kept.contains(&"fresh-9999999999999".to_owned()));
    }

    #[test]
    fn pending_folders_round_trip_and_an_empty_list_writes_nothing_new() {
        let tmp = tempfile::tempdir().unwrap();
        let runtime = rt();
        let mut deps = SystemReap {
            root: tmp.path().to_path_buf(),
            meta: tmp.path().to_path_buf(),
            rt: runtime.handle().clone(),
        };
        deps.set_pending(&[]);
        assert!(!tmp.path().join("reap-pending.json").exists());
        deps.set_pending(&["a".to_owned(), "b".to_owned()]);
        assert_eq!(deps.pending(), ["a", "b"]);
        deps.set_pending(&[]);
        assert_eq!(deps.pending(), Vec::<String>::new());
    }

    fn proc(id: u32, parent: u32) -> ProcInfo {
        serde_json::from_value(serde_json::json!({
            "pid": id, "ppid": parent, "comm": "x", "command": "x", "cpuPercent": 0.0, "cpuSeconds": 0.0,
            "rssKb": 1, "elapsedSeconds": 1, "env": {}
        }))
        .unwrap()
    }

    #[test]
    fn the_fronted_server_and_its_children_are_not_reap_candidates() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("server-ts.pid"), "20").unwrap();
        let procs = [
            proc(1, 0),
            proc(20, 1),
            proc(21, 20),
            proc(22, 21),
            proc(30, 1),
        ];
        let kept: Vec<u32> = without_servers(&procs, tmp.path())
            .iter()
            .map(|item| item.pid)
            .collect();
        assert_eq!(kept, [1, 30]);
    }

    #[test]
    fn reap_false_in_the_root_config_turns_the_pass_off() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("config.yml");
        fs::write(&cfg, "reap: false\n").unwrap();
        assert_eq!(
            enabled(tmp.path(), ob_provider_all::PROVIDERS.vocabulary()),
            Ok(false)
        );
        fs::write(&cfg, "{}\n").unwrap();
        assert_eq!(
            enabled(tmp.path(), ob_provider_all::PROVIDERS.vocabulary()),
            Ok(true)
        );
        fs::write(&cfg, "reap: [unclosed\n").unwrap();
        enabled(tmp.path(), ob_provider_all::PROVIDERS.vocabulary()).unwrap_err();
    }

    #[test]
    fn only_the_temp_files_of_dead_writers_are_swept() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["a.1.tmp", "b.2.tmp", "c.json"] {
            fs::write(tmp.path().join(name), "x").unwrap();
        }
        // far enough ahead that every file is past the grace
        let swept = sweep_dead_tmp(tmp.path(), &|pid| pid == 1, 4_000_000_000_000.0);
        assert_eq!(swept, ["b.2.tmp"]);
        assert!(tmp.path().join("a.1.tmp").exists());
        assert!(tmp.path().join("c.json").exists());
        assert!(!tmp.path().join("b.2.tmp").exists());
    }
}
