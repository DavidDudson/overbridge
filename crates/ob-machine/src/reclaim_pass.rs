//! The reclaim pass.
//!
//! Per-workspace reclaim (end the heavy trees of a workspace that alone holds the machine) and the
//! machine-pressure ladder (renice, stop, kill), run over injected ports. Dry run only logs.
//!
//! There is no pause rung: `pausable` and `idle` are unset, so the ladder never pauses a workspace.
//! A paused one is neither thawed nor removed here: its entry stays in `reclaim.json` and a line
//! in the pressure log says `overbridge thaw` is needed.

use std::path::Path;

use ob_proc::usage;
use ob_proto::history::{HistoryRecord, ReclaimRecord};
use ob_provider::Registry;
use serde_json::Number;

use crate::pressure::{self, Candidates, MachineConfig, Victim, describe_action, machine_line};
use crate::pressure_state::{PressureState, Sleeper};
use crate::reclaim::{self, Hog, Machine, program_of};
use crate::usage_record::{MachineRaw, MachineSample, sample_of};

/// The nice value of a deprioritised tree.
pub const MAX_NICE: i32 = 19;

/// Seconds between reclaim passes.
pub const PASS_SECONDS: u32 = 20;

/// A history file is cut to its newest half past this.
pub const HISTORY_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The signals a pass sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sig {
    Term,
    Kill,
    Stop,
    Cont,
}

impl Sig {
    /// The name the tests and the log use.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Term => "SIGTERM",
            Self::Kill => "SIGKILL",
            Self::Stop => "SIGSTOP",
            Self::Cont => "SIGCONT",
        }
    }
}

/// What a pass does to the machine's processes.
pub trait Os {
    /// Send `sig`; a process that is already gone is not an error.
    fn signal(&self, pid: u32, sig: Sig);
    fn alive(&self, pid: u32) -> bool;
    /// Set the nice value of every thread of `pids`.
    fn renice(&self, nice: i32, pids: &[u32]);
    /// Continue `pids` after `seconds` even if everything else is gone.
    fn watchdog(&self, pids: &[u32], seconds: u64);
    fn sleep(&self, seconds: u64);
}

/// Where a pass says what it did.
pub trait Effects {
    /// Type `text` into the workspace's agent; false when it could not.
    fn tell(&self, ws: &str, text: &str) -> bool;
    /// Append a record to the workspace's history; best effort.
    fn record(&self, ws: &str, record: &ReclaimRecord);
    fn log(&self, line: &str);
    /// Stopped processes of `ws` were continued outside a ladder step.
    fn released(&self, _ws: &str, _why: &'static str) {}
}

/// One reclaimed workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reclaimed {
    pub ws: String,
    pub pids: Vec<u32>,
    pub told: bool,
}

/// What the per-workspace pass did.
#[derive(Debug, Clone, PartialEq)]
pub struct ReclaimReport {
    pub plan: reclaim::Plan,
    pub reclaimed: Vec<Reclaimed>,
}

/// Everything the per-workspace pass reads.
#[derive(Debug, Clone, Copy)]
pub struct ReclaimDeps<'a> {
    pub providers: Registry,
    pub config: &'a reclaim::Config,
    pub snapshot: &'a usage::Snapshot,
    /// False when the sample had no earlier one to measure CPU against: only memory counts then.
    pub cpu_measured: bool,
    pub machine: Machine,
    pub state: &'a reclaim::State,
    /// Processes never ended: the server and this pass.
    pub protected: &'a [u32],
    pub now: f64,
}

/// A whole number as JSON prints it (`5`, never `5.0`).
fn whole(count: f64) -> Number {
    count
        .round()
        .to_string()
        .parse()
        .unwrap_or_else(|_| Number::from(0_u64))
}

fn epoch(count: f64) -> u64 {
    count.max(0.0).round().to_string().parse().unwrap_or(0)
}

fn count(num: usize) -> u64 {
    u64::try_from(num).unwrap_or(u64::MAX)
}

fn programs(labels: impl Iterator<Item = String>) -> Vec<String> {
    labels
        .map(|line| program_of(&line).unwrap_or_else(|| "unknown".to_owned()))
        .collect()
}

/// One pass: count each workspace's streak, and end the heavy trees of the ones over a limit for long enough. The state
/// to keep is in the report's plan; the caller writes it unless this is a dry run.
pub fn reclaim_pass(
    deps: &ReclaimDeps<'_>,
    os: &dyn Os,
    fx: &dyn Effects,
    dry_run: bool,
    store: &dyn Fn(&reclaim::State),
) -> ReclaimReport {
    let plan = reclaim::plan(&reclaim::Input {
        providers: deps.providers,
        groups: &deps.snapshot.groups,
        machine: deps.machine,
        cpu_measured: deps.cpu_measured,
        config: deps.config,
        state: deps.state,
        now: deps.now,
    });
    if dry_run {
        return ReclaimReport {
            plan,
            reclaimed: Vec::new(),
        };
    }
    store(&plan.state);
    let reclaimed = plan
        .hogs
        .iter()
        .map(|hog| end_hog(hog, deps, os, fx))
        .collect();
    ReclaimReport { plan, reclaimed }
}

fn end_hog(hog: &Hog, deps: &ReclaimDeps<'_>, os: &dyn Os, fx: &dyn Effects) -> Reclaimed {
    // children first, so a parent cannot respawn them; never a protected pid
    let pids: Vec<u32> = hog
        .roots
        .iter()
        .flat_map(|reply| reply.pids.iter().copied())
        .filter(|item| *item > 1 && !deps.protected.contains(item))
        .collect();
    signal_all(os, &pids, Sig::Term);
    os.sleep(deps.config.grace_seconds);
    let alive: Vec<u32> = pids
        .iter()
        .copied()
        .filter(|item| os.alive(*item))
        .collect();
    signal_all(os, &alive, Sig::Kill);

    let told = fx.tell(
        &hog.ws,
        &reclaim::message(hog, deps.config.samples, PASS_SECONDS),
    );
    fx.record(
        &hog.ws,
        &ReclaimRecord {
            at: epoch(deps.now),
            reason: hog.reason.name().to_owned(),
            cpu_percent: whole(hog.cpu_percent),
            mem_percent: whole(hog.mem_percent),
            procs: count(pids.len()),
            killed: programs(hog.roots.iter().take(5).map(|reply| reply.label.clone())),
            told,
            action: None,
            command: None,
            slept_ms: None,
            extra: ob_proto::extra::Extra::new(),
        },
    );
    Reclaimed {
        ws: hog.ws.clone(),
        pids,
        told,
    }
}

/// The history line of a record.
#[must_use]
pub fn history_line(record: &ReclaimRecord) -> Option<String> {
    serde_json::to_string(&HistoryRecord::Reclaim(Box::new(record.clone()))).ok()
}

/// Everything the machine loop reads.
pub struct PressureDeps<'a> {
    pub providers: Registry,
    pub config: &'a reclaim::Config,
    /// A fresh read of the machine; `None` off Linux, where there is nothing to read.
    pub raw: Option<MachineRaw>,
    /// A fresh usage sample; `None` when the process list cannot be read.
    pub snapshot: Option<&'a usage::Snapshot>,
    pub machine: Machine,
    /// A workspace's priority class rank (0 highest), and how many classes there are.
    pub class_rank: &'a dyn Fn(&str) -> usize,
    pub behind: &'a dyn Fn(&str) -> u32,
    pub class_count: usize,
    pub state: PressureState,
    pub now: f64,
}

impl std::fmt::Debug for PressureDeps<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("PressureDeps")
            .field("now", &self.now)
            .field("class_count", &self.class_count)
            .finish_non_exhaustive()
    }
}

/// What the machine loop did.
#[derive(Debug, Clone, PartialEq)]
pub struct PressureReport {
    pub plan: pressure::Plan,
    pub sample: MachineSample,
    pub dry_run: bool,
    /// The state to store, with the effects' own changes folded in.
    pub keep: PressureState,
}

/// What a pass leaves behind when it does not reach the planner.
#[derive(Debug, Clone, PartialEq)]
pub enum PressureOutcome {
    /// The loop is off: nothing is held stopped any more, and this state is stored.
    Off(PressureState),
    /// The process list could not be read: sleepers past their cap were continued; this state is stored.
    NoSnapshot(PressureState),
    /// The machine cannot be read (not Linux): nothing was done.
    NoMachine,
    Ran(Box<PressureReport>),
}

/// Continue sleepers the ladder's own steps did not resume, saying why.
fn release_all(os: &dyn Os, fx: &dyn Effects, sleepers: &[Sleeper], why: &'static str) {
    cont_all(os, sleepers);
    for sleeper in sleepers {
        fx.released(&sleeper.ws, why);
    }
}

fn cont_all(os: &dyn Os, sleepers: &[Sleeper]) {
    for pid in sleepers.iter().flat_map(|text| text.pids.iter().copied()) {
        os.signal(pid, Sig::Cont);
    }
}

/// The loop's state at the start of a pass. When the loop is off, or a configured dry run, nothing
/// an earlier setting stopped stays stopped; an off loop ends the pass here. A `force_dry` run
/// touches nothing. Paused workspaces stay recorded.
fn settle(
    deps: &PressureDeps<'_>,
    os: &dyn Os,
    fx: &dyn Effects,
    force_dry: bool,
) -> Result<PressureState, Box<PressureOutcome>> {
    let reclaim = deps.config;
    let item: &MachineConfig = &reclaim.machine;
    let before = deps.state.clone();
    if force_dry || !(!reclaim.enabled || !item.enabled || item.dry_run) {
        return Ok(before);
    }
    release_all(
        os,
        fx,
        &before.asleep,
        "the machine loop is off or a dry run",
    );
    if !reclaim.enabled || !item.enabled {
        return Err(Box::new(PressureOutcome::Off(PressureState {
            paused: before.paused,
            ..PressureState::default()
        })));
    }
    Ok(PressureState {
        asleep: Vec::new(),
        deprioritised: Vec::new(),
        ..before
    })
}

/// The cap on how long anything sleeps holds even when the process list cannot be read.
fn no_snapshot(
    deps: &PressureDeps<'_>,
    os: &dyn Os,
    fx: &dyn Effects,
    live: PressureState,
    raw: MachineRaw,
) -> PressureOutcome {
    let cap = u64_ms(deps.config.machine.sleep_max_seconds);
    let (expired, kept): (Vec<Sleeper>, Vec<Sleeper>) = live
        .asleep
        .iter()
        .cloned()
        .partition(|text| deps.now - text.since >= cap);
    release_all(os, fx, &expired, "stopped for the longest time allowed");
    PressureOutcome::NoSnapshot(PressureState {
        asleep: kept,
        prev: Some(raw),
        ..live
    })
}

/// One pass over the machine. A `force_dry` run (the CLI flag) touches nothing, not even what is asleep or the loop's counters.
pub fn pressure_pass(
    deps: &PressureDeps<'_>,
    os: &dyn Os,
    fx: &dyn Effects,
    force_dry: bool,
    store: &dyn Fn(&PressureState),
) -> PressureOutcome {
    let reclaim = deps.config;
    let item: &MachineConfig = &reclaim.machine;
    let dry_run = force_dry || item.dry_run;
    let state = match settle(deps, os, fx, force_dry) {
        Ok(state) => state,
        Err(done) => return *done,
    };
    let Some(raw) = deps.raw else {
        return PressureOutcome::NoMachine;
    };
    let sample = sample_of(&raw, state.prev.as_ref());
    // a sleeper whose processes all exited is no sleeper
    let mut live = PressureState {
        asleep: state
            .asleep
            .iter()
            .filter(|text| text.pids.iter().any(|entry| os.alive(*entry)))
            .cloned()
            .collect(),
        ..state
    };

    let Some(snapshot) = deps.snapshot else {
        return no_snapshot(deps, os, fx, live, raw);
    };
    // no pause rung: paused workspaces stay recorded and out of the plan, so they cannot hold an
    // episode open
    let paused = std::mem::take(&mut live.paused);

    let plan = pressure::plan(&pressure::Input {
        candidates: Candidates {
            providers: deps.providers,
            groups: &snapshot.groups,
            machine: deps.machine,
            class_rank: deps.class_rank,
            behind: deps.behind,
            class_count: deps.class_count,
            config: item,
        },
        pausable: None,
        idle: None,
        sample: &sample,
        state: &live,
        now: deps.now,
    });
    let note = pressure::Note {
        machine: machine_line(&sample),
        reasons: plan.assessment.reasons.clone(),
        sleep_max_seconds: item.sleep_max_seconds,
    };

    // a dry run records what it would do and keeps nothing asleep
    let mut keep = PressureState {
        prev: Some(raw),
        paused,
        ..plan.state.clone()
    };
    if !keep.paused.is_empty() && plan.assessment.calm && plan.state.clear == item.clear_samples {
        fx.log(&format!(
            "{} paused workspaces stay paused: the server does not thaw them. Run overbridge thaw",
            keep.paused.len()
        ));
    }
    if dry_run {
        keep.asleep.clear();
        keep.deprioritised.clear();
    }

    let base = Base {
        reason: if plan.assessment.cpu_hot {
            "cpu"
        } else {
            "memory"
        },
        cpu: sample.cpu_percent.unwrap_or(0.0),
        mem: sample.mem_used_percent,
    };
    // the state is stored before anything is stopped, so a crash mid-way leaves the sleepers on record
    if !force_dry {
        store(&keep);
    }
    let step = Step {
        note: &note,
        base: &base,
        deps,
        os,
        fx,
        sleep_max: item.sleep_max_seconds,
        grace: reclaim.grace_seconds,
    };
    for action in &plan.actions {
        keep = if dry_run {
            fx.log(&format!(
                "dry run: would {} ({}; {})",
                describe_action(action),
                note.machine,
                note.reasons.join("; ")
            ));
            keep
        } else {
            apply(action, keep, &step)
        };
    }

    PressureOutcome::Ran(Box::new(PressureReport {
        plan,
        sample,
        dry_run,
        keep,
    }))
}

/// What every record of one pass shares.
struct Base {
    reason: &'static str,
    cpu: f64,
    mem: f64,
}

fn step_record(
    base: &Base,
    deps: &PressureDeps<'_>,
    procs: usize,
    killed: Vec<String>,
    told: bool,
) -> ReclaimRecord {
    ReclaimRecord {
        at: epoch(deps.now),
        reason: base.reason.to_owned(),
        cpu_percent: whole(base.cpu),
        mem_percent: whole(base.mem),
        procs: count(procs),
        killed,
        told,
        action: None,
        command: None,
        slept_ms: None,
        extra: ob_proto::extra::Extra::new(),
    }
}

/// Pids in the order a stop freezes them: parents before children so nothing respawns, a check's wrapper last.
fn stop_order(pids: &[u32]) -> Vec<u32> {
    pids.iter().rev().copied().collect()
}

/// What one action needs besides itself.
struct Step<'a> {
    note: &'a pressure::Note,
    base: &'a Base,
    deps: &'a PressureDeps<'a>,
    os: &'a dyn Os,
    fx: &'a dyn Effects,
    sleep_max: u64,
    grace: u64,
}

fn signal_all(os: &dyn Os, pids: &[u32], sig: Sig) {
    for pid in pids {
        os.signal(*pid, sig);
    }
}

fn apply(action: &pressure::Action, keep: PressureState, text: &Step<'_>) -> PressureState {
    let (os, fx, deps, base, note) = (text.os, text.fx, text.deps, text.base, text.note);
    match action {
        pressure::Action::Resume { sleeper, why } => {
            cont_all(os, std::slice::from_ref(sleeper));
            let mut rec = step_record(
                base,
                deps,
                sleeper.pids.len(),
                programs(std::iter::once(sleeper.label.clone())),
                false,
            );
            rec.action = Some("resume".to_owned());
            rec.command = Some(sleeper.label.clone());
            rec.slept_ms = Some(whole(deps.now - sleeper.since));
            fx.record(&sleeper.ws, &rec);
            fx.released(&sleeper.ws, why.name());
            fx.log(&format!(
                "resumed {}: {} ({})",
                sleeper.ws,
                reclaim::clip(&sleeper.label, 80),
                why.name()
            ));
            keep
        }
        pressure::Action::Unpause { paused, .. } | pressure::Action::Remove { paused } => {
            // the planner is never handed paused workspaces, so this is a safeguard
            fx.log(&format!(
                "{} is paused: the server does not thaw workspaces. Run overbridge thaw {}",
                paused.ws, paused.ws
            ));
            keep
        }
        pressure::Action::Pause { victim } => {
            fx.log(&format!(
                "could not pause {}: the server does not pause workspaces",
                victim.ws
            ));
            let mut pause_failed = keep.pause_failed;
            if !pause_failed.contains(&victim.ws) {
                pause_failed.push(victim.ws.clone());
            }
            PressureState {
                paused: keep
                    .paused
                    .into_iter()
                    .filter(|item| item.ws != victim.ws)
                    .collect(),
                pause_failed,
                ..keep
            }
        }
        pressure::Action::Deprioritise { victim } => {
            os.renice(MAX_NICE, &victim.pids);
            record_victim(victim, action, text, false);
            fx.log(&format!(
                "deprioritised {}: {} ({})",
                victim.ws,
                reclaim::clip(&victim.label, 80),
                note.machine
            ));
            keep
        }
        pressure::Action::Sleep { victim } => {
            os.watchdog(&victim.stop_pids, text.sleep_max.saturating_add(30));
            signal_all(os, &stop_order(&victim.stop_pids), Sig::Stop);
            let told = tell_victim(action, note, fx);
            record_victim(victim, action, text, told);
            fx.log(&format!(
                "stopped {}: {} ({})",
                victim.ws,
                reclaim::clip(&victim.label, 80),
                note.machine
            ));
            keep
        }
        pressure::Action::Kill { victim, .. } => {
            // a stopped tree has to run to see the TERM, and a stopped check wrapper has to run to see its child die
            signal_all(os, &victim.stop_pids, Sig::Cont);
            signal_all(os, &victim.pids, Sig::Term);
            os.sleep(text.grace);
            let alive: Vec<u32> = victim
                .pids
                .iter()
                .copied()
                .filter(|item| os.alive(*item))
                .collect();
            signal_all(os, &alive, Sig::Kill);
            let told = tell_victim(action, note, fx);
            record_victim(victim, action, text, told);
            fx.log(&format!(
                "killed {}: {} ({})",
                victim.ws,
                reclaim::clip(&victim.label, 80),
                note.machine
            ));
            keep
        }
    }
}

fn tell_victim(action: &pressure::Action, note: &pressure::Note, fx: &dyn Effects) -> bool {
    action
        .victim()
        .zip(pressure::message(action, note))
        .is_some_and(|(value, text)| fx.tell(&value.ws, &text))
}

fn record_victim(value: &Victim, action: &pressure::Action, text: &Step<'_>, told: bool) {
    let mut rec = step_record(
        text.base,
        text.deps,
        value.pids.len(),
        programs(std::iter::once(value.label.clone())),
        told,
    );
    rec.action = Some(action.name().to_owned());
    rec.command = Some(value.label.clone());
    text.fx.record(&value.ws, &rec);
}

fn u64_ms(seconds: u64) -> f64 {
    u32::try_from(seconds.saturating_mul(1_000)).map_or_else(|_| f64::from(u32::MAX), f64::from)
}

/// Whether the directory of `meta` holds a history file for `ws` (for tests).
#[must_use]
pub fn history_file(meta: &Path, ws: &str) -> std::path::PathBuf {
    ob_history::store::file_for(&meta.join("history"), ws)
}
