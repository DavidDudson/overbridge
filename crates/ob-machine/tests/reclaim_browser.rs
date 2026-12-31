//! The browser panel in the machine-pressure ladder: a restartable victim, killed first and never stopped.
use ob_machine::pressure::{self, Action, Candidates, Input, MachineConfig, VictimKind};
use ob_machine::pressure_state::PressureState;
use ob_machine::reclaim::Machine;
use ob_machine::usage_record::MachineSample;
use ob_proc::usage::{Group, GroupKind, ProcNode};
use pretty_assertions::assert_eq;

const PROVIDERS: ob_provider::Registry = ob_provider::Registry::new(&[
    ob_provider_rust::PROVIDER,
    ob_provider_nx::PROVIDER,
    ob_provider_typescript::PROVIDER,
]);

const PANEL: &str = "chromium --app=http://localhost:3000/ --class=overbridge-browser-ws1 --user-data-dir=/meta/browser/r/ws1";

fn node(pid: u32, label: &str, cpu_percent: f64, rss_kb: u64, children: Vec<ProcNode>) -> ProcNode {
    ProcNode {
        pid,
        comm: label.split(' ').next().unwrap_or("").to_owned(),
        label: label.to_owned(),
        cpu_percent,
        rss_kb,
        elapsed_seconds: 600.0,
        gpu_percent: None,
        children,
    }
}

fn group(roots: Vec<ProcNode>) -> Group {
    Group {
        name: "ws1".to_owned(),
        kind: GroupKind::Workspace,
        cpu_percent: 0.0,
        rss_kb: 0,
        gpu_percent: None,
        procs: roots.len(),
        roots,
        subagents: Vec::new(),
    }
}

fn config() -> Result<MachineConfig, serde_json::Error> {
    serde_json::from_value(serde_json::json!({
        "enabled": true, "dryRun": false, "cpuLimit": 90.0, "memoryPercent": 90.0,
        "memoryCritical": 97.0, "swapRate": 1000.0, "psiMemory": 100.0, "psiCpu": 100.0,
        "samples": 1, "clearSamples": 3, "cooldownSeconds": 0, "sleepMaxSeconds": 300,
        "pause": false, "pauseDieSeconds": 0, "minShare": 5.0, "protect": []
    }))
}

/// What the first hot pass does over the groups, the panel's tree among them.
fn first_action(groups: &[Group], state: &PressureState) -> Result<Vec<Action>, serde_json::Error> {
    let config = config()?;
    let sample = MachineSample {
        at: 1000.0,
        cpu_percent: Some(99.0),
        mem_used_percent: 50.0,
        mem_avail_kb: 8_000_000.0,
        mem_total_kb: 16_000_000.0,
        swap_used_percent: 0.0,
        swap_rate: None,
        psi: None,
        gpu_percent: None,
    };
    let rank = |_: &str| 0;
    let candidates = Candidates {
        providers: PROVIDERS,
        groups,
        machine: Machine {
            cores: 4,
            mem_kb: 16_000_000.0,
        },
        class_rank: &rank,
        behind: &|_| 0,
        class_count: 1,
        config: &config,
    };
    Ok(pressure::plan(&Input {
        candidates,
        pausable: None,
        idle: None,
        sample: &sample,
        state,
        now: 1_000_000.0,
    })
    .actions)
}

#[test]
fn a_small_panel_is_a_browser_victim() {
    let panel = node(
        10,
        PANEL,
        1.0,
        50_000,
        vec![node(11, "chromium --type=renderer", 1.0, 50_000, vec![])],
    );
    let victims = pressure::victims_of(
        PROVIDERS,
        &group(vec![panel]),
        Machine {
            cores: 4,
            mem_kb: 16_000_000.0,
        },
        5.0,
    );
    let kinds: Vec<(VictimKind, Vec<u32>)> = victims
        .into_iter()
        .map(|item| (item.kind, item.pids))
        .collect();
    assert_eq!(kinds, [(VictimKind::Browser, vec![11, 10])]);
}

#[test]
fn the_panel_is_killed_before_a_build_tree_is_stopped() -> Result<(), serde_json::Error> {
    let build = node(
        20,
        "overbridge check x -- cargo build",
        0.0,
        0,
        vec![node(21, "cargo build", 300.0, 4_000_000, vec![])],
    );
    let groups = [group(vec![node(10, PANEL, 1.0, 2_000_000, vec![]), build])];
    // the first rung is renice; a state that already reniced ws1 leaves stopping or killing
    let reniced = PressureState {
        deprioritised: vec!["ws1".to_owned()],
        ..PressureState::default()
    };
    let actions = first_action(&groups, &reniced)?;
    let picked: Vec<(&str, u32)> = actions
        .iter()
        .filter_map(|action| action.victim().map(|victim| (action.name(), victim.pid)))
        .collect();
    assert_eq!(picked, [("kill", 10)]);

    Ok(())
}

#[test]
fn a_tiny_panel_does_not_take_the_rung_from_a_build_tree() -> Result<(), serde_json::Error> {
    let build = node(
        20,
        "overbridge check x -- cargo build",
        0.0,
        0,
        vec![node(21, "cargo build", 300.0, 4_000_000, vec![])],
    );
    let groups = [group(vec![node(10, PANEL, 1.0, 50_000, vec![]), build])];
    let reniced = PressureState {
        deprioritised: vec!["ws1".to_owned()],
        ..PressureState::default()
    };
    let picked: Vec<(&str, u32)> = first_action(&groups, &reniced)?
        .iter()
        .filter_map(|action| action.victim().map(|victim| (action.name(), victim.pid)))
        .collect();
    assert_eq!(picked, [("sleep", 21)]);

    Ok(())
}

#[test]
fn a_command_that_only_quotes_the_flag_is_not_a_panel() {
    let quoting = node(
        30,
        "sh -c rg -- --class=overbridge-browser-ws1",
        1.0,
        50_000,
        vec![],
    );
    let victims = pressure::victims_of(
        PROVIDERS,
        &group(vec![quoting]),
        Machine {
            cores: 4,
            mem_kb: 16_000_000.0,
        },
        0.0,
    );
    assert_eq!(
        victims.iter().any(|item| item.kind == VictimKind::Browser),
        false
    );
}

#[test]
fn a_panel_alone_is_never_stopped_or_reniced() -> Result<(), serde_json::Error> {
    let groups = [group(vec![node(10, PANEL, 300.0, 50_000, vec![])])];
    let actions = first_action(&groups, &PressureState::default())?;
    let names: Vec<&str> = actions.iter().map(Action::name).collect();
    assert_eq!(names, ["kill"]);

    Ok(())
}
