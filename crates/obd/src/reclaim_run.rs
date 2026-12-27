//! The shell of the reclaim pass: real signals, renice, the detached SIGCONT watchdog, agent notices,
//! history and the state files. The decisions are in `reclaim`, `pressure` and `reclaim_pass`.

use crate::pass;
use crate::top_store::TopStore;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};

use ob_automation::Note;
use ob_fs::SystemPace;
use ob_fs::inbox::{Notice, push};
use ob_proc::Procs;
use ob_proc::model::ProcInfo;
use ob_proc::usage::{self, GroupKind};
use ob_proto::history::{HistoryRecord, ReclaimRecord};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::Value;
use tokio::runtime::Handle;

use crate::pressure_state::{
    PressureState, read_pressure, read_reclaim, write_pressure, write_reclaim,
};
use crate::reclaim::{self, Machine};
use crate::reclaim_pass::{
    Effects, HISTORY_MAX_BYTES, Os, PressureDeps, PressureOutcome, PressureReport, ReclaimDeps,
    ReclaimReport, Sig, pressure_pass, reclaim_pass,
};
use crate::usage_pass::{Against, COMPARABLE_MS, sample, server_pid};
use crate::usage_record::{append, read_machine};

/// The real process effects.
#[derive(Debug)]
pub struct SystemOs {
    pub rt: Handle,
}

fn pid_of(pid: u32) -> Option<Pid> {
    i32::try_from(pid).ok().and_then(Pid::from_raw)
}

impl Os for SystemOs {
    fn signal(&self, pid: u32, sig: Sig) {
        let Some(target) = pid_of(pid) else { return };
        let signal = match sig {
            Sig::Term => Signal::TERM,
            Sig::Kill => Signal::KILL,
            Sig::Stop => Signal::STOP,
            Sig::Cont => Signal::CONT,
        };
        // already gone is fine
        if let Err(err) = kill_process(target, signal) {
            tracing::debug!(pid, signal = sig.name(), error = %err, "signal not delivered");
        }
    }

    fn alive(&self, pid: u32) -> bool {
        ob_fs::liveness::pid_alive(pid)
    }

    fn renice(&self, nice: i32, pids: &[u32]) {
        crate::priority_run::renice_threads(&Procs::system(), nice, pids);
    }

    fn watchdog(&self, pids: &[u32], seconds: u64) {
        let spawned = Command::new("sh")
            .args([
                "-c",
                "sleep \"$1\"; shift; kill -CONT \"$@\" 2>/dev/null",
                "sh",
            ])
            .arg(seconds.to_string())
            .args(pids.iter().map(u32::to_string))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn();
        match spawned {
            // reaped when it ends, so it never lingers as a zombie while the daemon lives; it outlives the daemon on purpose
            Ok(mut child) => {
                crate::job_record::count_child();
                std::thread::spawn(move || child.wait());
            }
            Err(err) => tracing::warn!(error = %err, "could not start the SIGCONT watchdog"),
        }
    }

    fn sleep(&self, seconds: u64) {
        self.rt
            .block_on(tokio::time::sleep(std::time::Duration::from_secs(seconds)));
    }
}

/// The real effects: the agent's inbox, history and the pressure log.
#[derive(Debug)]
pub struct SystemEffects<'a> {
    pub meta: &'a Path,
    pub now_ms: f64,
    /// Whether the pass did anything to a process.
    pub acted: Cell<bool>,
}

impl<'a> SystemEffects<'a> {
    #[must_use]
    pub const fn new(meta: &'a Path, now_ms: f64) -> Self {
        Self {
            meta,
            now_ms,
            acted: Cell::new(false),
        }
    }

    /// The pass's own entry when it touched no process.
    fn note_idle(&self, dry_run: bool) {
        if !dry_run && !self.acted.get() {
            let note = Note::idle(("reclaim", "scan"), "no process to act on");
            self.journal().note(&note);
        }
    }

    fn journal(&self) -> ob_automation::Log {
        automation_log(self.meta)
    }
}

fn automation_log(meta: &Path) -> ob_automation::Log {
    ob_cli::automation_log(meta.parent().unwrap_or(meta), meta)
}

/// The log's name for what a history record did; an unnamed one ended a workspace's heavy trees.
fn action_of(record: &ReclaimRecord) -> &'static str {
    match record.action.as_deref() {
        Some("resume") => "resume",
        Some("deprioritise") => "renice",
        Some("sleep") => "stop",
        _ => "kill",
    }
}

impl Effects for SystemEffects<'_> {
    fn tell(&self, ws: &str, text: &str) -> bool {
        push(self.meta, ws, Notice::Info, text, &SystemPace).is_some()
    }

    fn record(&self, ws: &str, record: &ReclaimRecord) {
        // a resume is logged by `released`, with why it resumed
        if action_of(record) != "resume" {
            let why = format!("{}: {}", record.reason, record.killed.join(", "));
            let note = Note::done(("reclaim", action_of(record)), &why);
            self.journal().note(&note.ws(ws));
        }
        self.acted.set(true);
        let rec = HistoryRecord::Reclaim(Box::new(record.clone()));
        // history is best effort
        if let Err(err) = append(&self.meta.join("history"), ws, &rec, HISTORY_MAX_BYTES) {
            tracing::debug!(error = %err, "could not append a reclaim record");
        }
    }

    fn released(&self, ws: &str, why: &'static str) {
        let note = Note::done(("reclaim", "resume"), why);
        self.journal().note(&note.ws(ws));
        self.acted.set(true);
    }

    fn log(&self, line: &str) {
        let stamped = format!("{} {line}\n", iso(self.now_ms));
        let written = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.meta.join("pressure.log"))
            .and_then(|mut file| file.write_all(stamped.as_bytes()));
        if let Err(err) = written {
            tracing::debug!(error = %err, "could not write the pressure log");
        }
    }
}

/// The ISO 8601 UTC text of `ms`, for a time after 1970.
#[must_use]
pub fn iso(ms: f64) -> String {
    let total: u64 = ms.max(0.0).floor().to_string().parse().unwrap_or(0);
    let (secs, millis) = (total / 1_000, total % 1_000);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let third = days.saturating_add(719_468);
    let era = third / 146_097;
    let doe = third % 146_097;
    let yoe = doe
        .saturating_sub(doe / 1_460)
        .saturating_add(doe / 36_524)
        .saturating_sub(doe / 146_096)
        / 365;
    let year_days = yoe
        .saturating_mul(365)
        .saturating_add(yoe / 4)
        .saturating_sub(yoe / 100);
    let doy = doe.saturating_sub(year_days);
    let mp = doy.saturating_mul(5).saturating_add(2) / 153;
    let month_days = mp.saturating_mul(153).saturating_add(2) / 5;
    let day = doy.saturating_sub(month_days).saturating_add(1);
    let month = if mp < 10 {
        mp.saturating_add(3)
    } else {
        mp.saturating_sub(9)
    };
    let year = yoe
        .saturating_add(era.saturating_mul(400))
        .saturating_add(u64::from(month <= 2));
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

/// The `reclaim` block of the root config.
pub(crate) fn load_config(root: &Path) -> Result<reclaim::Config, pass::Failure> {
    let layers =
        ob_config::load_root_layers(&root.join("config.yml")).map_err(|err| err.to_string())?;
    let block = layers
        .to_json()
        .get("reclaim")
        .cloned()
        .ok_or_else(|| "config has no reclaim block".to_owned())?;
    serde_json::from_value(block)
        .map_err(|err| pass::Failure::from(format!("reclaim config: {err}")))
}

/// A workspace's priority class rank from the classes of the root config and its top cache.
fn ranks(
    root: &Path,
    tops: &TopStore,
    snapshot: &usage::Snapshot,
) -> (HashMap<String, usize>, usize, usize) {
    let classes: Vec<Value> = ob_config::load_root_layers(&root.join("config.yml"))
        .ok()
        .and_then(|left| left.check_classes().as_array().cloned())
        .unwrap_or_default();
    let name_of = |ch: &Value| ch.get("name").and_then(Value::as_str).map(str::to_owned);
    let default_name = classes
        .iter()
        .find(|ch| ch.get("default").and_then(Value::as_bool) == Some(true))
        .or_else(|| classes.first())
        .and_then(name_of)
        .unwrap_or_default();
    let position = |name: &str| {
        classes
            .iter()
            .position(|ch| name_of(ch).as_deref() == Some(name))
    };
    let fallback = position(&default_name).unwrap_or(0);
    let by_ws = snapshot
        .groups
        .iter()
        .filter(|group| group.kind == GroupKind::Workspace)
        .map(|group| {
            let rank = tops.get(&group.name).map_or(0, |top| {
                top.get("priority")
                    .and_then(Value::as_str)
                    .and_then(position)
                    .unwrap_or(fallback)
            });
            (group.name.clone(), rank)
        })
        .collect();
    (by_ws, fallback, classes.len())
}

fn pid_file(meta: &Path, stem: &str) -> Option<u32> {
    fs::read_to_string(meta.join(format!("{stem}.pid")))
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|pred| *pred > 0)
}

/// Processes a pass never ends: obd, its parent and the upstream.
fn protected_pids(meta: &Path) -> Vec<u32> {
    let parent = rustix::process::getppid().and_then(|pred| u32::try_from(pred.as_raw_pid()).ok());
    [
        Some(std::process::id()),
        parent,
        server_pid(meta),
        pid_file(meta, "server-ts"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn cores() -> u32 {
    std::thread::available_parallelism()
        .ok()
        .and_then(|count| u32::try_from(count.get()).ok())
        .unwrap_or(1)
}

/// A usage sample taken by the usage pass of this tick, and whether it had an earlier one to measure CPU against.
#[derive(Debug, Clone)]
pub struct Taken {
    pub snapshot: usage::Snapshot,
    pub measured: bool,
}

/// Whether the stored sample is recent enough to measure a CPU share against.
#[must_use]
pub fn measured(previous: Option<&usage::Snapshot>, now: f64) -> bool {
    previous.is_some_and(|pred| now - pred.at < COMPARABLE_MS)
}

/// What one reclaim pass did: the per-workspace reclaimer (`None` when it is off) and the machine loop (`None` when it did not reach
/// the planner).
#[derive(Debug, Clone, PartialEq)]
pub struct RunReport {
    pub reclaim: Option<ReclaimReport>,
    pub machine: Option<PressureReport>,
    pub pressure: Option<PressureState>,
}

/// What one reclaim pass reads: the process boundary, the environment and the clock, injected by the caller.
#[derive(Debug, Clone, Copy)]
pub struct Pass<'a> {
    pub root: &'a Path,
    pub meta: &'a Path,
    pub rt: &'a Handle,
    pub procs: &'a [ProcInfo],
    /// The tick's own usage sample; without it the shared process list is sampled in the pass.
    pub taken: Option<&'a Taken>,
    pub previous: Option<&'a usage::Snapshot>,
    pub held: Option<&'a PressureState>,
    pub tops: &'a TopStore,
    pub now: f64,
    pub dry_run: bool,
}

/// The reclaim file of a disabled pass: only when it ran, so a stale one is never read as current.
fn store_disabled(meta: &Path, now: f64) {
    if let Err(err) = write_reclaim(
        meta,
        &reclaim::State {
            at: now,
            ..reclaim::State::default()
        },
    ) {
        tracing::warn!(error = %err, "could not write reclaim.json");
    }
}

/// One reclaim pass: the per-workspace reclaimer, then the machine loop.
///
/// # Errors
///
/// Returns `Err` when the reclaim config cannot be read or has no `reclaim` block; the sleepers are continued first.
pub fn run_reported(pass: &Pass<'_>) -> Result<RunReport, pass::Failure> {
    let Pass {
        root,
        meta,
        rt,
        procs,
        taken,
        previous,
        held,
        tops,
        now,
        dry_run,
    } = *pass;
    let config = match load_config(root) {
        Ok(config) => config,
        Err(err) => {
            // a broken config must not leave trees stopped: the sleepers are continued, then the error is reported
            let resumed = resume_sleepers(meta, rt);
            tracing::warn!(workspaces = ?resumed, "reclaim config unreadable: continued what was held stopped");
            return Err(err);
        }
    };
    let mut own = None;
    let ticket = taken.unwrap_or_else(|| {
        own.insert(Taken {
            measured: measured(previous, now),
            snapshot: sample(root, meta, procs, now, Against::cpu(previous)),
        })
    });
    let (snapshot, cpu_measured) = (&ticket.snapshot, ticket.measured);
    let os = SystemOs { rt: rt.clone() };
    let fx = SystemEffects::new(meta, now);
    let raw = read_machine(now);
    let machine = Machine {
        cores: cores(),
        mem_kb: raw.as_ref().map_or(0.0, |result| result.mem_total_kb),
    };

    let reclaim = if config.enabled {
        let state = read_reclaim(meta);
        let protected = protected_pids(meta);
        let store = |text_s: &reclaim::State| {
            if let Err(err) = write_reclaim(meta, text_s) {
                tracing::warn!(error = %err, "could not write reclaim.json");
            }
        };
        Some(reclaim_pass(
            &ReclaimDeps {
                config: &config,
                snapshot,
                cpu_measured,
                machine,
                state: &state,
                protected: &protected,
                now,
            },
            &os,
            &fx,
            dry_run,
            &store,
        ))
    } else {
        store_disabled(meta, now);
        None
    };

    let (by_ws, fallback, class_count) = ranks(root, tops, snapshot);
    let class_rank = move |ws: &str| by_ws.get(ws).copied().unwrap_or(fallback);
    let kept = RefCell::new(None);
    let store_pressure = |text_s: &PressureState| {
        kept.replace(Some(text_s.clone()));
        if let Err(err) = write_pressure(meta, text_s) {
            tracing::warn!(error = %err, "could not write reclaim.json");
        }
    };
    let mut state = read_pressure(meta);
    if let Some(held) = held {
        state.take_measured(held);
    }
    let outcome = pressure_pass(
        &PressureDeps {
            config: &config,
            raw,
            snapshot: Some(snapshot),
            machine,
            class_rank: &class_rank,
            class_count,
            state,
            now,
        },
        &os,
        &fx,
        dry_run,
        &store_pressure,
    );
    fx.note_idle(dry_run);
    let calm = matches!(outcome, PressureOutcome::NoMachine).then(PressureState::default);
    let machine = kept_pressure(outcome, dry_run, &store_pressure);
    Ok(RunReport {
        reclaim,
        machine,
        pressure: kept.into_inner().or(calm),
    })
}

/// The machine loop's report, after the state it left is stored (a dry run stores none of its own).
fn kept_pressure(
    outcome: PressureOutcome,
    dry_run: bool,
    store: &dyn Fn(&PressureState),
) -> Option<PressureReport> {
    match outcome {
        PressureOutcome::Off(text_s) | PressureOutcome::NoSnapshot(text_s) => {
            store(&text_s);
            None
        }
        PressureOutcome::Ran(report) => {
            if !dry_run {
                store(&report.keep);
            }
            Some(*report)
        }
        PressureOutcome::NoMachine => None,
    }
}

/// SIGCONT every recorded sleeper and forget them: obd's exit. Returns the workspaces resumed.
#[must_use]
pub fn resume_sleepers(meta: &Path, rt: &Handle) -> Vec<String> {
    let os = SystemOs { rt: rt.clone() };
    let resumed = crate::pressure_state::resume_all(meta, &|pid| os.signal(pid, Sig::Cont))
        .unwrap_or_default();
    for ws in &resumed {
        let note = Note::done(("reclaim", "resume"), "nothing may stay stopped now");
        automation_log(meta).note(&note.ws(ws));
    }

    resumed
}

#[cfg(test)]
mod journal_tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_resumed_process_is_logged_and_only_an_idle_pass_logs_its_scan() {
        let root = tempfile::tempdir().expect("tempdir");
        let meta = root.path().join(".overbridge");
        let busy = SystemEffects::new(&meta, 0.0);

        busy.released("w1", "pressure eased");
        busy.note_idle(false);
        SystemEffects::new(&meta, 0.0).note_idle(true);
        SystemEffects::new(&meta, 0.0).note_idle(false);

        let mut found: Vec<_> = automation_log(&meta)
            .page(&ob_automation::Query::default())
            .entries
            .into_iter()
            .map(|entry| (entry.action, entry.workspace))
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                ("resume".to_owned(), Some("w1".to_owned())),
                ("scan".to_owned(), None),
            ]
        );
    }
}
