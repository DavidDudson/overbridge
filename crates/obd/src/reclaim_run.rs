//! The shell of the reclaim pass: real signals, renice, the detached SIGCONT watchdog, typing into the agent's pane,
//! history and the state files. The decisions are in `reclaim`, `pressure` and `reclaim_pass`.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use ob_mux::{Mux, SystemExec, TmuxMux, TmuxOptions};
use ob_proc::Procs;
use ob_proc::model::ProcInfo;
use ob_proc::usage::{GroupKind, UsageSnapshot};
use ob_proto::history::{HistoryRecord, ReclaimRecord};
use rustix::process::{Pid, Signal, kill_process, setpriority_process};
use serde_json::Value;
use tokio::runtime::Handle;

use crate::pressure_state::{
    PressureState, read_pressure, read_reclaim, write_pressure, write_reclaim,
};
use crate::reclaim::{Machine, ReclaimConfig, ReclaimState};
use crate::reclaim_pass::{
    Effects, HISTORY_MAX_BYTES, Os, PressureDeps, PressureOutcome, ReclaimDeps, Sig, pressure_pass,
    reclaim_pass,
};
use crate::usage_pass::{COMPARABLE_MS, live_session, read_usage, sample, server_pid};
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
        if let Err(e) = kill_process(target, signal) {
            tracing::debug!(pid, signal = sig.name(), error = %e, "signal not delivered");
        }
    }

    fn alive(&self, pid: u32) -> bool {
        crate::files::pid_alive(pid)
    }

    fn renice(&self, nice: i32, pids: &[u32]) {
        let procs = Procs::system();
        pids.iter()
            .flat_map(|p| procs.thread_ids(*p))
            .filter_map(pid_of)
            .for_each(|tid| {
                if let Err(e) = setpriority_process(Some(tid), nice) {
                    tracing::debug!(tid = tid.as_raw_pid(), error = %e, "renice refused");
                }
            });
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
            Err(e) => tracing::warn!(error = %e, "could not start the SIGCONT watchdog"),
        }
    }

    fn sleep(&self, seconds: u64) {
        self.rt
            .block_on(tokio::time::sleep(std::time::Duration::from_secs(seconds)));
    }
}

/// The real effects: the agent's pane, history and the pressure log.
#[derive(Debug)]
pub struct SystemEffects<'a> {
    pub meta: &'a Path,
    pub now_ms: f64,
}

/// `flatLine`: control characters become a space, then trim.
fn flat_line(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in text.chars() {
        if matches!(c as u32, 0..=0x1f | 0x7f) {
            gap = true;
        } else {
            if gap {
                out.push(' ');
                gap = false;
            }
            out.push(c);
        }
    }
    out.trim().to_owned()
}

impl Effects for SystemEffects<'_> {
    fn tell(&self, ws: &str, text: &str) -> bool {
        let Some(session) = live_session(self.meta) else {
            return false;
        };
        let mux = TmuxMux::new(
            SystemExec::default(),
            TmuxOptions {
                session,
                ..TmuxOptions::default()
            },
        );
        let title = format!("{ws} · claude");
        let flat = flat_line(text);
        mux.list_panes()
            .into_iter()
            .find(|p| !p.exited && p.tab == ws && p.title == title)
            .is_some_and(|pane| !flat.is_empty() && mux.send_text(&pane.id, &flat))
    }

    fn record(&self, ws: &str, record: &ReclaimRecord) {
        let rec = HistoryRecord::Reclaim(Box::new(record.clone()));
        // history is best effort
        if let Err(e) = append(&self.meta.join("history"), ws, &rec, HISTORY_MAX_BYTES) {
            tracing::debug!(error = %e, "could not append a reclaim record");
        }
    }

    fn log(&self, line: &str) {
        let stamped = format!("{} {line}\n", iso(self.now_ms));
        let written = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.meta.join("pressure.log"))
            .and_then(|mut f| f.write_all(stamped.as_bytes()));
        if let Err(e) = written {
            tracing::debug!(error = %e, "could not write the pressure log");
        }
    }
}

/// `new Date(ms).toISOString()`, for a time after 1970.
#[must_use]
pub fn iso(ms: f64) -> String {
    let total: u64 = ms.max(0.0).floor().to_string().parse().unwrap_or(0);
    let (secs, millis) = (total / 1_000, total % 1_000);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

/// The `reclaim` block of the root config.
pub fn load_config(root: &Path) -> Result<ReclaimConfig, String> {
    let layers =
        ob_config::load_root_layers(&root.join("config.yml")).map_err(|e| e.to_string())?;
    let block = layers
        .to_json()
        .get("reclaim")
        .cloned()
        .ok_or_else(|| "config has no reclaim block".to_owned())?;
    serde_json::from_value(block).map_err(|e| format!("reclaim config: {e}"))
}

/// A workspace's priority class rank from the classes of the root config and its top cache.
fn ranks(
    root: &Path,
    meta: &Path,
    snapshot: &UsageSnapshot,
) -> (HashMap<String, usize>, usize, usize) {
    let classes: Vec<Value> = ob_config::load_root_layers(&root.join("config.yml"))
        .ok()
        .and_then(|l| l.check_classes().as_array().cloned())
        .unwrap_or_default();
    let name_of = |c: &Value| c.get("name").and_then(Value::as_str).map(str::to_owned);
    let default_name = classes
        .iter()
        .find(|c| c.get("default").and_then(Value::as_bool) == Some(true))
        .or_else(|| classes.first())
        .and_then(name_of)
        .unwrap_or_default();
    let position = |name: &str| {
        classes
            .iter()
            .position(|c| name_of(c).as_deref() == Some(name))
    };
    let fallback = position(&default_name).unwrap_or(0);
    let by_ws = snapshot
        .groups
        .iter()
        .filter(|g| g.kind == GroupKind::Workspace)
        .map(|g| {
            let priority = fs::read_to_string(meta.join("top").join(format!("{}.json", g.name)))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .and_then(|v| v.get("priority").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_default();
            (g.name.clone(), position(&priority).unwrap_or(fallback))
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
        .filter(|p| *p > 0)
}

/// Processes a pass never ends: obd, its parent and the TS server.
fn protected_pids(meta: &Path) -> Vec<u32> {
    let parent = rustix::process::getppid().and_then(|p| u32::try_from(p.as_raw_pid()).ok());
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
        .and_then(|n| u32::try_from(n.get()).ok())
        .unwrap_or(1)
}

/// A usage sample taken by the usage pass of this tick, and whether it had an earlier one to measure CPU against.
#[derive(Debug, Clone)]
pub struct Taken {
    pub snapshot: UsageSnapshot,
    pub measured: bool,
}

/// Whether the stored sample is recent enough to measure a CPU share against.
#[must_use]
pub fn measured(meta: &Path, now: f64) -> bool {
    read_usage(meta).is_some_and(|p| now - p.at < COMPARABLE_MS)
}

/// One reclaim pass: the per-workspace reclaimer, then the machine loop. `taken` is the tick's own usage sample; without
/// it the shared process list is sampled here.
pub fn run(
    root: &Path,
    meta: &Path,
    rt: &Handle,
    procs: &[ProcInfo],
    taken: Option<&Taken>,
    now: f64,
    dry_run: bool,
) -> Result<(), String> {
    let config = match load_config(root) {
        Ok(config) => config,
        Err(e) => {
            // a broken config must not leave trees stopped: the sleepers are continued, then the error is reported
            let resumed = resume_sleepers(meta, rt);
            tracing::warn!(workspaces = ?resumed, "reclaim config unreadable: continued what was held stopped");
            return Err(e);
        }
    };
    let own;
    let (snapshot, cpu_measured) = if let Some(t) = taken {
        (&t.snapshot, t.measured)
    } else {
        let before = measured(meta, now);
        own = sample(root, meta, procs, now);
        (&own, before)
    };
    let os = SystemOs { rt: rt.clone() };
    let fx = SystemEffects { meta, now_ms: now };
    let raw = read_machine(now);
    let machine = Machine {
        cores: cores(),
        mem_kb: raw.as_ref().map_or(0.0, |r| r.mem_total_kb),
    };

    if config.enabled {
        let state = read_reclaim(meta);
        let protected = protected_pids(meta);
        let store = |s: &ReclaimState| {
            if let Err(e) = write_reclaim(meta, s) {
                tracing::warn!(error = %e, "could not write reclaim.json");
            }
        };
        reclaim_pass(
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
        );
    } else if let Err(e) = write_reclaim(
        meta,
        &ReclaimState {
            at: now,
            ..ReclaimState::default()
        },
    ) {
        tracing::warn!(error = %e, "could not write reclaim.json");
    }

    let (by_ws, fallback, class_count) = ranks(root, meta, snapshot);
    let class_rank = move |ws: &str| by_ws.get(ws).copied().unwrap_or(fallback);
    let store_pressure = |s: &PressureState| {
        if let Err(e) = write_pressure(meta, s) {
            tracing::warn!(error = %e, "could not write pressure.json");
        }
    };
    let outcome = pressure_pass(
        &PressureDeps {
            config: &config,
            raw,
            snapshot: Some(snapshot),
            machine,
            class_rank: &class_rank,
            class_count,
            state: read_pressure(meta),
            now,
        },
        &os,
        &fx,
        dry_run,
        &store_pressure,
    );
    match outcome {
        PressureOutcome::Off(s) | PressureOutcome::NoSnapshot(s) => store_pressure(&s),
        PressureOutcome::Ran(report) if !dry_run => store_pressure(&report.keep),
        PressureOutcome::Ran(_) | PressureOutcome::NoMachine => {}
    }
    Ok(())
}

/// SIGCONT every recorded sleeper and forget them: obd's exit. Returns the workspaces resumed.
pub fn resume_sleepers(meta: &Path, rt: &Handle) -> Vec<String> {
    let os = SystemOs { rt: rt.clone() };
    crate::pressure_state::resume_all(meta, &|pid| os.signal(pid, Sig::Cont)).unwrap_or_default()
}
