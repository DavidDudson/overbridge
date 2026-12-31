//! The reclaim pass over fake ports: what is sent to which process, in which order, and what is stored first.
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use ob_machine::pressure_state::{PressureState, Sleeper};
use ob_machine::reclaim::{self, Machine, Streak};
use ob_machine::reclaim_pass::{
    Effects, Os, PressureDeps, PressureOutcome, ReclaimDeps, Sig, pressure_pass, reclaim_pass,
};
use ob_machine::usage_record::{CpuTimes, MachineRaw};
use ob_proc::usage;
use ob_proto::history::ReclaimRecord;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const PROVIDERS: ob_provider::Registry = ob_provider::Registry::new(&[
    ob_provider_rust::PROVIDER,
    ob_provider_nx::PROVIDER,
    ob_provider_typescript::PROVIDER,
]);

type Log = Rc<RefCell<Vec<String>>>;

struct FakeOs {
    log: Log,
    alive: HashSet<u32>,
}

impl Os for FakeOs {
    fn signal(&self, pid: u32, sig: Sig) {
        self.log.borrow_mut().push(format!("{} {pid}", sig.name()));
    }
    fn alive(&self, pid: u32) -> bool {
        self.alive.contains(&pid)
    }
    fn renice(&self, nice: i32, pids: &[u32]) {
        self.log
            .borrow_mut()
            .push(format!("renice {nice} {pids:?}"));
    }
    fn watchdog(&self, pids: &[u32], seconds: u64) {
        self.log
            .borrow_mut()
            .push(format!("watchdog {pids:?} {seconds}"));
    }
    fn sleep(&self, seconds: u64) {
        self.log.borrow_mut().push(format!("sleep {seconds}"));
    }
}

struct FakeFx {
    log: Log,
}

impl Effects for FakeFx {
    fn tell(&self, ws: &str, _text: &str) -> bool {
        self.log.borrow_mut().push(format!("tell {ws}"));
        true
    }
    fn record(&self, ws: &str, record: &ReclaimRecord) {
        let action = record
            .action
            .clone()
            .unwrap_or_else(|| "reclaim".to_owned());
        self.log.borrow_mut().push(format!("record {ws} {action}"));
    }
    fn log(&self, line: &str) {
        self.log.borrow_mut().push(format!("log {line}"));
    }
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn fixture() -> Res<Value> {
    Ok(serde_json::from_str(include_str!(
        "../../../proto/fixtures/reclaim/cases.json"
    ))?)
}

fn config(value: &Value) -> Res<reclaim::Config> {
    Ok(serde_json::from_value(
        value
            .pointer("/reclaim/0/input/config")
            .cloned()
            .ok_or("config")?,
    )?)
}

fn snapshot(value: &Value) -> Res<usage::Snapshot> {
    let groups = value.pointer("/reclaim/0/input/groups").ok_or("groups")?;
    Ok(serde_json::from_value(
        json!({"at": 0, "groups": groups, "cpuSeconds": {}}),
    )?)
}

const MACHINE: Machine = Machine {
    cores: 4,
    mem_kb: 16_000_000.0,
};

fn world(alive: &[u32]) -> (Log, FakeOs, FakeFx) {
    let log = Log::default();
    let os = FakeOs {
        log: Rc::clone(&log),
        alive: alive.iter().copied().collect(),
    };
    let fx = FakeFx {
        log: Rc::clone(&log),
    };
    (log, os, fx)
}

fn lines(log: &Log) -> Vec<String> {
    log.borrow().clone()
}

#[test]
fn reclaim_ends_the_heavy_tree_children_first_and_kills_what_survives_the_term() -> Res<()> {
    let value = fixture()?;
    let (cfg, snap) = (config(&value)?, snapshot(&value)?);
    let (log, os, fx) = world(&[213]);
    let state = reclaim::State {
        at: 100_000.0,
        streaks: [("mid".to_owned(), Streak { cpu: 2, mem: 0 })].into(),
    };
    let deps = ReclaimDeps {
        providers: PROVIDERS,
        config: &cfg,
        snapshot: &snap,
        cpu_measured: true,
        machine: MACHINE,
        state: &state,
        protected: &[],
        now: 120_000.0,
    };
    let stored = Rc::clone(&log);

    let report = reclaim_pass(&deps, &os, &fx, false, &|text| {
        stored
            .borrow_mut()
            .push(format!("store {}", text.streaks.len()));
    });

    assert_eq!(
        lines(&log),
        [
            "store 0",
            "SIGTERM 212",
            "SIGTERM 213",
            "SIGTERM 211",
            "sleep 5",
            "SIGKILL 213",
            "tell mid",
            "record mid reclaim"
        ],
        "the reclaim steps in order"
    );
    assert_eq!(report.reclaimed.len(), 1, "one workspace reclaimed");
    Ok(())
}

#[test]
fn reclaim_never_signals_a_protected_pid() -> Res<()> {
    let value = fixture()?;
    let (cfg, snap) = (config(&value)?, snapshot(&value)?);
    let (log, os, fx) = world(&[]);
    let state = reclaim::State {
        at: 100_000.0,
        streaks: [("mid".to_owned(), Streak { cpu: 2, mem: 0 })].into(),
    };
    let deps = ReclaimDeps {
        providers: PROVIDERS,
        config: &cfg,
        snapshot: &snap,
        cpu_measured: true,
        machine: MACHINE,
        state: &state,
        protected: &[213],
        now: 120_000.0,
    };

    drop(reclaim_pass(&deps, &os, &fx, false, &|_| {}));

    assert_eq!(
        lines(&log)[..3],
        ["SIGTERM 212", "SIGTERM 211", "sleep 5"],
        "the protected pid is skipped"
    );
    Ok(())
}

#[test]
fn a_reclaim_dry_run_touches_nothing_and_stores_nothing() -> Res<()> {
    let value = fixture()?;
    let (cfg, snap) = (config(&value)?, snapshot(&value)?);
    let (log, os, fx) = world(&[212]);
    let state = reclaim::State {
        at: 100_000.0,
        streaks: [("mid".to_owned(), Streak { cpu: 2, mem: 0 })].into(),
    };
    let deps = ReclaimDeps {
        providers: PROVIDERS,
        config: &cfg,
        snapshot: &snap,
        cpu_measured: true,
        machine: MACHINE,
        state: &state,
        protected: &[],
        now: 120_000.0,
    };

    let report = reclaim_pass(&deps, &os, &fx, true, &|_| {
        log.borrow_mut().push("store".to_owned());
    });

    assert_eq!(lines(&log), Vec::<String>::new(), "a dry run does nothing");
    assert_eq!(report.plan.hogs.len(), 1, "the hog is still planned");
    Ok(())
}

fn raw(avail_kb: f64, busy: f64) -> MachineRaw {
    MachineRaw {
        gpu_percent: None,
        at: 1_000_000.0,
        cpu: CpuTimes {
            busy,
            total: if busy > 0.0 { 100.0 } else { 0.0 },
        },
        cpu_percent: None,
        mem_total_kb: 16_000_000.0,
        mem_avail_kb: avail_kb,
        swap_total_kb: 0.0,
        swap_free_kb: 0.0,
        swap_pages: None,
        psi: None,
    }
}

fn rank(ws: &str) -> usize {
    match ws {
        "top" => 0,
        "mid" => 1,
        _ => 2,
    }
}

fn held(state: PressureState) -> PressureState {
    PressureState {
        hot: 3,
        acted_at: 0.0,
        prev: Some(raw(8_000_000.0, 0.0)),
        ..state
    }
}

struct World {
    log: Log,
    os: FakeOs,
    fx: FakeFx,
}

/// Where a pressure pass starts: the stored state, the machine reading and whether it is a dry run.
struct Start {
    state: PressureState,
    raw: MachineRaw,
    force_dry: bool,
}

fn run(
    item: &World,
    cfg: &reclaim::Config,
    snap: Option<&usage::Snapshot>,
    start: Start,
) -> PressureOutcome {
    let Start {
        state,
        raw,
        force_dry,
    } = start;
    let deps = PressureDeps {
        providers: PROVIDERS,
        config: cfg,
        raw: Some(raw),
        snapshot: snap,
        machine: MACHINE,
        class_rank: &rank,
        behind: &|_| 0,
        class_count: 3,
        state,
        now: 5_000_000.0,
    };
    let stored = Rc::clone(&item.log);

    pressure_pass(&deps, &item.os, &item.fx, force_dry, &|_| {
        stored.borrow_mut().push("store".to_owned());
    })
}

fn niced() -> Vec<String> {
    ["mid", "low", "tiny"].map(str::to_owned).to_vec()
}

#[test]
fn a_hot_machine_stops_the_next_tree_after_storing_the_state() -> Res<()> {
    let value = fixture()?;
    let (cfg, snap) = (config(&value)?, snapshot(&value)?);
    let (log, os, fx) = world(&[330]);
    let state = held(PressureState {
        deprioritised: niced(),
        ..PressureState::default()
    });

    let out = run(
        &World {
            log: Rc::clone(&log),
            os,
            fx,
        },
        &cfg,
        Some(&snap),
        Start {
            state,
            raw: raw(8_000_000.0, 95.0),
            force_dry: false,
        },
    );

    let got = lines(&log);
    assert_eq!(
        got[..3],
        ["store", "watchdog [330] 630", "SIGSTOP 330"],
        "store, arm the watchdog, then stop"
    );
    assert!(
        got.iter().any(|line| line.starts_with("log stopped low")),
        "{got:?}"
    );
    let PressureOutcome::Ran(report) = out else {
        panic!("{out:?}")
    };
    assert_eq!(
        report
            .keep
            .asleep
            .iter()
            .map(|text| text.ws.as_str())
            .collect::<Vec<_>>(),
        ["low"],
        "low is asleep"
    );
    Ok(())
}

#[test]
fn critical_memory_continues_then_terms_then_kills_the_survivor() -> Res<()> {
    let value = fixture()?;
    let (cfg, snap) = (config(&value)?, snapshot(&value)?);
    let (log, os, fx) = world(&[330]);
    let state = held(PressureState {
        deprioritised: niced(),
        ..PressureState::default()
    });

    drop(run(
        &World {
            log: Rc::clone(&log),
            os,
            fx,
        },
        &cfg,
        Some(&snap),
        Start {
            state,
            raw: raw(320_000.0, 0.0),
            force_dry: false,
        },
    ));

    assert_eq!(
        lines(&log)[..5],
        [
            "store",
            "SIGCONT 330",
            "SIGTERM 330",
            "sleep 5",
            "SIGKILL 330"
        ],
        "continue, term, then kill the survivor"
    );
    Ok(())
}

#[test]
fn a_pressure_dry_run_logs_the_step_and_signals_nothing() -> Res<()> {
    let value = fixture()?;
    let (cfg, snap) = (config(&value)?, snapshot(&value)?);
    let (log, os, fx) = world(&[330]);
    let state = held(PressureState {
        deprioritised: niced(),
        ..PressureState::default()
    });

    drop(run(
        &World {
            log: Rc::clone(&log),
            os,
            fx,
        },
        &cfg,
        Some(&snap),
        Start {
            state,
            raw: raw(8_000_000.0, 95.0),
            force_dry: true,
        },
    ));

    let got = lines(&log);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].starts_with("log dry run: would "), "{got:?}");
    Ok(())
}

#[test]
fn a_loop_turned_off_continues_what_it_held_stopped_and_forgets_it() -> Res<()> {
    let value = fixture()?;
    let mut cfg = config(&value)?;
    cfg.enabled = false;
    let (log, os, fx) = world(&[330]);
    let sleeper = Sleeper {
        ws: "low".to_owned(),
        pids: vec![331, 330],
        label: "tsc".to_owned(),
        since: 1.0,
    };
    let state = PressureState {
        asleep: vec![sleeper],
        hot: 2,
        ..PressureState::default()
    };

    let out = run(
        &World {
            log: Rc::clone(&log),
            os,
            fx,
        },
        &cfg,
        None,
        Start {
            state,
            raw: raw(8_000_000.0, 0.0),
            force_dry: false,
        },
    );

    assert_eq!(
        lines(&log),
        ["SIGCONT 331", "SIGCONT 330"],
        "the held sleepers are continued"
    );
    assert_eq!(
        out,
        PressureOutcome::Off(PressureState::default()),
        "the state is forgotten"
    );
    Ok(())
}

#[test]
fn a_sleeper_past_its_cap_is_continued_when_the_process_list_is_unreadable() -> Res<()> {
    let value = fixture()?;
    let cfg = config(&value)?;
    let (log, os, fx) = world(&[330, 220]);
    let old = Sleeper {
        ws: "low".to_owned(),
        pids: vec![330],
        label: "tsc".to_owned(),
        since: 1.0,
    };
    let young = Sleeper {
        ws: "mid".to_owned(),
        pids: vec![220],
        label: "jest".to_owned(),
        since: 4_990_000.0,
    };
    let state = PressureState {
        asleep: vec![old, young],
        ..PressureState::default()
    };

    let out = run(
        &World {
            log: Rc::clone(&log),
            os,
            fx,
        },
        &cfg,
        None,
        Start {
            state,
            raw: raw(8_000_000.0, 0.0),
            force_dry: false,
        },
    );

    assert_eq!(
        lines(&log),
        ["SIGCONT 330"],
        "only the old sleeper is continued"
    );
    let PressureOutcome::NoSnapshot(kept) = out else {
        panic!("{out:?}")
    };
    assert_eq!(
        kept.asleep
            .iter()
            .map(|text| text.ws.as_str())
            .collect::<Vec<_>>(),
        ["mid"],
        "mid keeps sleeping"
    );
    Ok(())
}

#[test]
fn a_calm_machine_continues_the_oldest_sleeper_and_records_the_resume() -> Res<()> {
    let value = fixture()?;
    let (cfg, snap) = (config(&value)?, snapshot(&value)?);
    let (log, os, fx) = world(&[330, 220]);
    let old = Sleeper {
        ws: "low".to_owned(),
        pids: vec![330],
        label: "tsc".to_owned(),
        since: 4_900_000.0,
    };
    let young = Sleeper {
        ws: "mid".to_owned(),
        pids: vec![220],
        label: "jest".to_owned(),
        since: 4_950_000.0,
    };
    let state = PressureState {
        asleep: vec![old, young],
        clear: 4,
        level: 2,
        prev: Some(raw(8_000_000.0, 0.0)),
        ..PressureState::default()
    };

    let out = run(
        &World {
            log: Rc::clone(&log),
            os,
            fx,
        },
        &cfg,
        Some(&snap),
        Start {
            state,
            raw: raw(8_000_000.0, 0.0),
            force_dry: false,
        },
    );

    let got = lines(&log);
    assert_eq!(
        got[..3],
        ["store", "SIGCONT 330", "record low resume"],
        "store, continue, record"
    );
    assert!(got[3].starts_with("log resumed low: tsc"), "{got:?}");
    let PressureOutcome::Ran(report) = out else {
        panic!("{out:?}")
    };
    assert_eq!(
        report
            .keep
            .asleep
            .iter()
            .map(|text| text.ws.as_str())
            .collect::<Vec<_>>(),
        ["mid"],
        "mid keeps sleeping"
    );
    Ok(())
}

#[test]
fn workspaces_paused_by_the_ts_loop_stay_recorded_and_do_not_hold_the_episode_open() -> Res<()> {
    let value = fixture()?;
    let (cfg, snap) = (config(&value)?, snapshot(&value)?);
    let (log, os, fx) = world(&[]);
    let paused = ob_machine::pressure_state::Paused {
        ws: "low".to_owned(),
        since: 1.0,
        idle: None,
    };
    let state = PressureState {
        paused: vec![paused],
        deprioritised: niced(),
        clear: 4,
        level: 1,
        prev: Some(raw(8_000_000.0, 0.0)),
        ..PressureState::default()
    };

    let out = run(
        &World {
            log: Rc::clone(&log),
            os,
            fx,
        },
        &cfg,
        Some(&snap),
        Start {
            state,
            raw: raw(8_000_000.0, 0.0),
            force_dry: false,
        },
    );

    let PressureOutcome::Ran(report) = out else {
        panic!("{out:?}")
    };
    assert_eq!(
        report.keep.paused.len(),
        1,
        "the paused workspace stays recorded"
    );
    assert_eq!(
        (report.keep.level, report.keep.deprioritised.len()),
        (0, 0),
        "the episode is closed"
    );
    Ok(())
}
