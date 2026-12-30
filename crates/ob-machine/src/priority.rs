//! The CPU priority pass: renice each workspace's processes to its class.
//!
//! On macOS it also moves them in or out of Darwin background. The effects are in `priority_run`.

use ob_fs::armada_priority::DEFAULT;
use std::collections::{BTreeMap, HashMap, HashSet};

use ob_proc::model::EnvProc;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The environment variable a workspace's agent and apps start with.
pub const WORKSPACE_ENV: &str = "OVERBRIDGE_NAME";

/// How Darwin background is applied: only macOS has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundPolicy {
    Darwin,
    None,
}

const UI_NICE: i32 = 1;
const DAEMON_NICE: i32 = 2;
const ORCHESTRATOR_NICE: i32 = 3;
const FIRST_AGENT_NICE: i32 = 4;
const SUBPROCESS_STEP: i32 = 2;
const AGENT_PROGRAMS: [&str; 2] = ["claude", "agy"];
const OVERBRIDGE_PROGRAMS: [&str; 2] = ["ob", "overbridge"];
const DAEMON_PROGRAM: &str = "obd";
const GUI_PROGRAM: &str = "ob-gui";
const MUX_PROGRAM: &str = "tmux";
const MAX_NICE: i32 = 19;
const NICE_STEP: i32 = 4;
/// The most a stage far from shipping adds to a subprocess's nice, under one class step.
const MAX_LAG: i32 = NICE_STEP - 1;

/// A check queue class from the root `priority-classes`, highest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Class {
    pub name: String,
    pub default: bool,
    pub nice: Option<i32>,
    pub background: bool,
}

impl Class {
    /// Reads the root config's `checkClasses` array; an entry with no name is left out.
    #[must_use]
    pub fn from_config(classes: &Value) -> Vec<Self> {
        classes.as_array().map_or_else(Vec::new, |left| {
            left.iter()
                .filter_map(|item| {
                    Some(Self {
                        name: item.get("name")?.as_str()?.to_owned(),
                        default: item.get("default").and_then(Value::as_bool) == Some(true),
                        nice: item
                            .get("nice")
                            .and_then(Value::as_i64)
                            .and_then(|count| i32::try_from(count).ok()),
                        background: item.get("background").and_then(Value::as_bool) == Some(true),
                    })
                })
                .collect()
        })
    }
}

/// What a class asks of the CPU scheduler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassTarget {
    pub name: String,
    pub nice: i32,
    pub background: bool,
    /// Added to the nice of the workspace's subprocesses, never to its agent's: a nice cannot be
    /// lowered again as the work nears shipping, so a long-lived agent must not get it.
    #[serde(default, skip_serializing_if = "no_lag")]
    pub lag: i32,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn no_lag(lag: &i32) -> bool {
    *lag == 0
}

/// The nice of the class at `rank` when it sets none: 4, 8, 12, ... up to 19.
#[must_use]
pub fn default_nice(rank: usize) -> i32 {
    let rank = i32::try_from(rank).unwrap_or(i32::MAX);
    MAX_NICE.min(FIRST_AGENT_NICE.saturating_add(rank.saturating_mul(NICE_STEP)))
}

fn subprocess_nice(agent: i32) -> i32 {
    MAX_NICE.min(agent.saturating_add(SUBPROCESS_STEP))
}

fn is_agent(comm: &str) -> bool {
    AGENT_PROGRAMS.iter().any(|name| comm.contains(name))
}

fn lineage<'a>(
    by_pid: &'a HashMap<u32, &'a EnvProc>,
    pid: u32,
) -> impl Iterator<Item = &'a EnvProc> {
    std::iter::successors(by_pid.get(&pid).copied(), |item| {
        by_pid.get(&item.ppid).copied()
    })
    .take(by_pid.len())
}

fn agents_and_above(procs: &[EnvProc]) -> HashSet<u32> {
    let by_pid = by_pid_of(procs);
    procs
        .iter()
        .filter(|item| is_agent(&item.comm))
        .flat_map(|item| lineage(&by_pid, item.pid).map(|above| above.pid))
        .collect()
}

fn infrastructure_nice(
    by_pid: &HashMap<u32, &EnvProc>,
    daemon: &HashSet<u32>,
    item: &EnvProc,
) -> Option<i32> {
    let orchestrated = lineage(by_pid, item.pid)
        .any(|above| is_agent(&above.comm) && above.env.as_deref() == Some(""));
    let ours = OVERBRIDGE_PROGRAMS.contains(&item.comm.as_str());

    if orchestrated {
        Some(ORCHESTRATOR_NICE)
    } else if item.comm == DAEMON_PROGRAM || (ours && daemon.contains(&item.pid)) {
        Some(DAEMON_NICE)
    } else if ours || item.comm.starts_with(MUX_PROGRAM) || item.comm.contains(GUI_PROGRAM) {
        Some(UI_NICE)
    } else {
        None
    }
}

fn infrastructure(
    procs: &[EnvProc],
    extra_protected: &[u32],
    owners: &HashMap<u32, String>,
) -> Vec<(i32, u32)> {
    let by_pid = by_pid_of(procs);
    let daemon: HashSet<u32> = extra_protected
        .iter()
        .flat_map(|pid| lineage(&by_pid, *pid).map(|above| above.pid))
        .collect();
    procs
        .iter()
        .filter(|item| !owners.contains_key(&item.pid))
        .filter_map(|item| {
            infrastructure_nice(&by_pid, &daemon, item)
                .filter(|nice| item.nice < *nice)
                .map(|nice| (nice, item.pid))
        })
        .collect()
}

/// Every class's target, highest first.
#[must_use]
pub fn class_targets(classes: &[Class]) -> Vec<ClassTarget> {
    classes
        .iter()
        .enumerate()
        .map(|(rank, item)| ClassTarget {
            name: item.name.clone(),
            nice: item.nice.unwrap_or_else(|| default_nice(rank)),
            background: item.background,
            lag: 0,
        })
        .collect()
}

fn default_class_name(classes: &[Class]) -> &str {
    classes
        .iter()
        .find(|item| item.default)
        .or_else(|| classes.first())
        .map_or("", |item| item.name.as_str())
}

/// An unknown name gets the default class's target.
#[must_use]
pub fn class_target(classes: &[Class], name: &str) -> ClassTarget {
    let rank = classes
        .iter()
        .position(|item| item.name == name)
        .unwrap_or_else(|| {
            let default = default_class_name(classes);
            classes
                .iter()
                .position(|item| item.name == default)
                .unwrap_or(0)
        });
    class_targets(classes)
        .into_iter()
        .nth(rank)
        .unwrap_or_else(|| ClassTarget {
            name: name.to_owned(),
            nice: default_nice(rank),
            background: false,
            lag: 0,
        })
}

/// A class's target under an armada priority: one step of nice for each step from the default. Nice
/// has too few levels to order by armada strictly before class.
#[must_use]
pub fn armada_target(target: ClassTarget, armada: u32) -> ClassTarget {
    let steps = i32::try_from(armada)
        .unwrap_or(i32::MAX)
        .saturating_sub(i32::try_from(DEFAULT).unwrap_or(0));
    let nice = target
        .nice
        .saturating_add(steps.saturating_mul(NICE_STEP))
        .clamp(1, MAX_NICE);

    ClassTarget { nice, ..target }
}

/// A class's target for a workspace `behind` steps from shipping (`ob_fs::closeness`).
#[must_use]
pub fn closeness_target(target: ClassTarget, behind: u32) -> ClassTarget {
    let lag = i32::try_from(behind / 2).map_or(MAX_LAG, |lag| lag.min(MAX_LAG));

    ClassTarget { lag, ..target }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    #[serde(rename = "class")]
    pub class_name: String,
    pub nice: i32,
    pub background: bool,
    pub procs: usize,
    /// Processes still at a lower class's nice after the class rose; only a restart lowers it.
    pub stuck: usize,
    /// Processes left in Darwin background, so a later pass can take them out.
    pub background_pids: Vec<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub at: u64,
    pub workspaces: BTreeMap<String, Workspace>,
}

/// One workspace a pass changes something for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub ws: String,
    /// Processes reniced or moved in or out of background.
    pub count: usize,
    pub reniced: usize,
    pub class_name: String,
    pub nice: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub moved: Vec<Moved>,
    /// Processes of no classed workspace taken out of background.
    pub restored: usize,
    pub renice: Vec<(i32, Vec<u32>)>,
    pub to_background: Vec<u32>,
    pub to_foreground: Vec<u32>,
    pub report: Report,
}

#[derive(Debug, Clone, Copy)]
pub struct PlanInput<'a> {
    pub procs: &'a [EnvProc],
    /// Never touched, on top of the multiplexers and their ancestors (the overbridge server).
    pub extra_protected: &'a [u32],
    /// In the order the pass walks them; a process of any other workspace is left alone.
    pub targets: &'a [(String, ClassTarget)],
    /// Every class's nice, to tell a nice this code set from one the user chose.
    pub class_nices: &'a [i32],
    pub previous: &'a BTreeMap<String, Workspace>,
    pub policy: BackgroundPolicy,
    pub now: u64,
}

fn by_pid_of(procs: &[EnvProc]) -> HashMap<u32, &EnvProc> {
    procs.iter().map(|item| (item.pid, item)).collect()
}

/// The multiplexers, everything above them, and `extra_protected` with its ancestors.
#[must_use]
pub fn protected_pids(procs: &[EnvProc], extra_protected: &[u32]) -> HashSet<u32> {
    let by_pid = by_pid_of(procs);
    let starts = procs
        .iter()
        .filter(|item| item.comm == "tmux")
        .map(|item| item.pid)
        .chain(extra_protected.iter().copied());
    let mut out = HashSet::new();
    for pid in starts {
        let mut cur = by_pid.get(&pid).copied();
        out.insert(pid);
        while let Some(item) = cur {
            if out.contains(&item.ppid) || !by_pid.contains_key(&item.ppid) {
                break;
            }
            out.insert(item.ppid);
            cur = by_pid.get(&item.ppid).copied();
        }
    }
    out
}

struct Walker<'a, State> {
    by_pid: HashMap<u32, &'a EnvProc>,
    protected: &'a HashSet<u32, State>,
    memo: HashMap<u32, Option<String>>,
}

impl<State: std::hash::BuildHasher> Walker<'_, State> {
    fn owner(&mut self, pid: u32, seen: &mut Vec<u32>) -> Option<String> {
        if let Some(found) = self.memo.get(&pid) {
            return found.clone();
        }
        let item = *self.by_pid.get(&pid)?;
        if self.protected.contains(&pid) || seen.contains(&pid) {
            return None;
        }
        let parent_env = self
            .by_pid
            .get(&item.ppid)
            .and_then(|entry| entry.env.as_ref());
        let sets_own_env = item.env.is_some() && item.env.as_ref() != parent_env;
        // an empty value (an orchestration tab) is set on purpose and means no workspace
        let found = if sets_own_env {
            item.env.clone().filter(|err| !err.is_empty())
        } else {
            seen.push(pid);
            let up = self.owner(item.ppid, seen);
            seen.pop();
            up
        };
        self.memo.insert(pid, found.clone());
        found
    }
}

/// A process belongs to the workspace of the nearest ancestor-or-self that set `OVERBRIDGE_NAME` (a
/// value differing from its parent's, not an inherited one), stopping at a protected process.
#[must_use]
pub fn workspace_of<State: std::hash::BuildHasher>(
    procs: &[EnvProc],
    protected: &HashSet<u32, State>,
) -> HashMap<u32, String> {
    let mut walker = Walker {
        by_pid: by_pid_of(procs),
        protected,
        memo: HashMap::new(),
    };
    procs
        .iter()
        .filter_map(|item| {
            walker
                .owner(item.pid, &mut Vec::new())
                .map(|ws| (item.pid, ws))
        })
        .collect()
}

struct Walk<'a> {
    ws: &'a str,
    to_renice: Vec<(i32, u32)>,
    to_background: Vec<u32>,
    to_foreground: Vec<u32>,
    entry: Workspace,
}

fn walk<'a>(
    input: &PlanInput<'_>,
    owners: &HashMap<u32, String>,
    agents: &HashSet<u32>,
    ws: &'a str,
    target: &ClassTarget,
) -> Walk<'a> {
    let darwin = input.policy == BackgroundPolicy::Darwin;
    let procs: Vec<&EnvProc> = input
        .procs
        .iter()
        .filter(|item| owners.get(&item.pid).is_some_and(|other| other == ws))
        .collect();
    let pids: HashSet<u32> = procs.iter().map(|item| item.pid).collect();
    let nice_of = |item: &EnvProc| {
        if agents.contains(&item.pid) {
            target.nice
        } else {
            MAX_NICE.min(subprocess_nice(target.nice).saturating_add(target.lag))
        }
    };
    let to_renice = procs
        .iter()
        .filter(|item| item.nice < nice_of(item))
        .map(|item| (nice_of(item), item.pid))
        .collect();
    let stuck = procs
        .iter()
        .filter(|item| {
            let plain = subprocess_nice(target.nice);
            // an earlier, larger lag stays on a running process
            item.nice > plain.saturating_add(target.lag)
                && (item.nice <= plain.saturating_add(MAX_LAG)
                    || input
                        .class_nices
                        .iter()
                        .any(|nice| [*nice, subprocess_nice(*nice)].contains(&item.nice)))
        })
        .count();
    let before: &[u32] = input
        .previous
        .get(ws)
        .map_or(&[], |elem| elem.background_pids.as_slice());
    let background = darwin && target.background;
    let to_background = if background {
        procs
            .iter()
            .map(|item| item.pid)
            .filter(|pid| !before.contains(pid))
            .collect()
    } else {
        Vec::new()
    };
    let to_foreground = if darwin && !background {
        before
            .iter()
            .copied()
            .filter(|item| pids.contains(item))
            .collect()
    } else {
        Vec::new()
    };
    let background_pids: Vec<u32> = if background {
        procs.iter().map(|item| item.pid).collect()
    } else {
        Vec::new()
    };
    Walk {
        ws,
        to_renice,
        to_background,
        to_foreground,
        entry: Workspace {
            class_name: target.name.clone(),
            nice: target.nice,
            background,
            procs: procs.len(),
            stuck,
            background_pids,
        },
    }
}

#[must_use]
pub fn plan(input: &PlanInput<'_>) -> Plan {
    let owners = workspace_of(
        input.procs,
        &protected_pids(input.procs, input.extra_protected),
    );
    let agents = agents_and_above(input.procs);
    let per_ws: Vec<Walk<'_>> = input
        .targets
        .iter()
        .map(|(ws, target)| walk(input, &owners, &agents, ws, target))
        .collect();

    // an entry with no target now (unknown class) comes out of background: that is reversible, a
    // guessed nice is not
    let orphaned: Vec<u32> = if input.policy == BackgroundPolicy::Darwin {
        input
            .previous
            .iter()
            .filter(|(ws, _)| !input.targets.iter().any(|(time, _)| time == *ws))
            .flat_map(|(ws, item)| {
                item.background_pids
                    .iter()
                    .copied()
                    .filter(|pid| owners.get(pid).is_some_and(|other| other == ws))
                    .collect::<Vec<_>>()
            })
            .collect()
    } else {
        Vec::new()
    };

    let renice = per_ws
        .iter()
        .flat_map(|item| item.to_renice.iter().copied())
        .chain(infrastructure(input.procs, input.extra_protected, &owners))
        .fold(
            BTreeMap::<i32, Vec<u32>>::new(),
            |mut by_nice, (nice, pid)| {
                by_nice.entry(nice).or_default().push(pid);
                by_nice
            },
        );

    let moved = per_ws
        .iter()
        .filter_map(|item| {
            let count = item
                .to_renice
                .len()
                .saturating_add(item.to_background.len())
                .saturating_add(item.to_foreground.len());

            (count > 0).then(|| Moved {
                ws: item.ws.to_owned(),
                count,
                reniced: item.to_renice.len(),
                class_name: item.entry.class_name.clone(),
                nice: item.entry.nice,
            })
        })
        .collect();

    Plan {
        moved,
        restored: orphaned.len(),
        renice: renice.into_iter().collect(),
        to_background: per_ws
            .iter()
            .flat_map(|item| item.to_background.iter().copied())
            .collect(),
        to_foreground: per_ws
            .iter()
            .flat_map(|item| item.to_foreground.iter().copied())
            .chain(orphaned)
            .collect(),
        report: Report {
            at: input.now,
            workspaces: per_ws
                .into_iter()
                .map(|item| (item.ws.to_owned(), item.entry))
                .collect(),
        },
    }
}

pub trait Config {
    /// The root `config.yml`'s `cpu-priority`: false stops every pass.
    fn enabled(&self) -> bool;
    /// Each live workspace's class name, as its top cache last recorded it; a workspace with none
    /// yet is left out. The numbers are the priority of its armada and its distance from shipping.
    fn classes(&self) -> Vec<(String, String, u32, u32)>;
    fn priority_classes(&self) -> Vec<Class>;
    fn policy(&self) -> BackgroundPolicy;
    fn now(&self) -> u64;
}

pub trait Procs {
    /// `None` when the list cannot be read: the pass then changes nothing.
    fn procs(&self) -> Option<Vec<EnvProc>>;
    /// Processes to leave alone besides the multiplexers: the server.
    fn extra_protected(&self) -> Vec<u32>;
    fn previous(&self) -> Report;
}

pub trait Effects {
    /// Renice every thread of `pids` to `nice`.
    fn renice(&mut self, nice: i32, pids: &[u32]);
    /// `taskpolicy -b -p pid` (`true`) or `taskpolicy -B -p pid` (`false`).
    fn background(&mut self, pid: u32, on: bool);
    fn write(&mut self, report: &Report);
    /// What a pass is about to change, for the record.
    fn noted(&mut self, _plan: &Plan) {}
}

/// Anything with the three parts, so a test can fake the effects.
pub trait ApplyDeps: Config + Procs + Effects {}

impl<Item: Config + Procs + Effects> ApplyDeps for Item {}

/// Takes processes an earlier pass put in Darwin background back out and forgets them.
/// Only a recorded pid that is still a workspace's process is touched: a stale report can name a
/// pid the OS has reused.
fn release(deps: &mut dyn ApplyDeps) -> Option<Report> {
    let procs = deps.procs()?;
    let mut restored = 0_usize;
    if deps.policy() == BackgroundPolicy::Darwin {
        let owners = workspace_of(&procs, &protected_pids(&procs, &deps.extra_protected()));
        let previous = deps.previous();
        for (ws, item) in &previous.workspaces {
            for pid in item
                .background_pids
                .iter()
                .filter(|pid| owners.get(pid).is_some_and(|entry| entry == ws))
            {
                deps.background(*pid, false);
                restored = restored.saturating_add(1);
            }
        }
    }
    let report = Report {
        at: deps.now(),
        workspaces: BTreeMap::new(),
    };
    if restored > 0 {
        deps.noted(&Plan {
            moved: Vec::new(),
            restored,
            renice: Vec::new(),
            to_background: Vec::new(),
            to_foreground: Vec::new(),
            report: report.clone(),
        });
    }
    deps.write(&report);
    Some(report)
}

/// Renices and moves each workspace's processes to its class, and records what was done.
/// `None` when the process list cannot be read, so the last report (and its background pids) stays.
pub fn apply(deps: &mut dyn ApplyDeps) -> Option<Report> {
    if !deps.enabled() {
        return release(deps);
    }
    let procs = deps.procs()?;
    let classes = deps.priority_classes();
    let targets: Vec<(String, ClassTarget)> = deps
        .classes()
        .into_iter()
        .map(|(ws, name, armada, behind)| {
            let target = armada_target(class_target(&classes, &name), armada);

            (ws, closeness_target(target, behind))
        })
        .collect();
    // a moved nice is still one this code set
    let class_nices: Vec<i32> = class_targets(&classes)
        .into_iter()
        .chain(targets.iter().map(|(_, target)| target.clone()))
        .map(|target| target.nice)
        .collect();
    let extra = deps.extra_protected();
    let previous = deps.previous();
    let plan = plan(&PlanInput {
        procs: &procs,
        extra_protected: &extra,
        targets: &targets,
        class_nices: &class_nices,
        previous: &previous.workspaces,
        policy: deps.policy(),
        now: deps.now(),
    });
    deps.noted(&plan);
    // a process that exits mid-pass makes these fail for that pid only; the next pass sees the rest
    for (nice, pids) in &plan.renice {
        deps.renice(*nice, pids);
    }
    for pid in &plan.to_background {
        deps.background(*pid, true);
    }
    for pid in &plan.to_foreground {
        deps.background(*pid, false);
    }
    deps.write(&plan.report);
    Some(plan.report)
}
