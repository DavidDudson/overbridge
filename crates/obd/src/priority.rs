//! The CPU priority pass: renice each workspace's processes to its class.
//!
//! On macOS it also moves them in or out of Darwin
//! background. Ports `src/cpu-priority.ts` (`planPriority`, `protectedPids`, `workspaceOf`), the class targets of
//! `src/check-priority.ts` and `applyPriority` of `src/cpu-priority-run.ts`; the real effects are in `priority_run`.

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

/// The lowest nice a workspace gets: the multiplexer and the sidebars stay at 0, above every workspace.
const MIN_WORKSPACE_NICE: i32 = 1;
const MAX_NICE: i32 = 19;
const NICE_STEP: i32 = 4;

/// A check queue class from the root `priority-classes`, highest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorityClass {
    pub name: String,
    pub default: bool,
    pub nice: Option<i32>,
    pub background: bool,
}

impl PriorityClass {
    /// The classes of the root config's `checkClasses` array; an entry with no name is left out.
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
}

/// The nice of the class at `rank` when it sets none: 1, 5, 9, ... up to 19.
#[must_use]
pub fn default_nice(rank: usize) -> i32 {
    let rank = i32::try_from(rank).unwrap_or(i32::MAX);
    MAX_NICE.min(MIN_WORKSPACE_NICE.saturating_add(rank.saturating_mul(NICE_STEP)))
}

/// Every class's target, highest first.
#[must_use]
pub fn class_targets(classes: &[PriorityClass]) -> Vec<ClassTarget> {
    classes
        .iter()
        .enumerate()
        .map(|(rank, item)| ClassTarget {
            name: item.name.clone(),
            nice: item.nice.unwrap_or_else(|| default_nice(rank)),
            background: item.background,
        })
        .collect()
}

fn default_class_name(classes: &[PriorityClass]) -> &str {
    classes
        .iter()
        .find(|item| item.default)
        .or_else(|| classes.first())
        .map_or("", |item| item.name.as_str())
}

/// The target of class `name`; an unknown name gets the default class's.
#[must_use]
pub fn class_target(classes: &[PriorityClass], name: &str) -> ClassTarget {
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
        })
}

/// What one pass found and set for a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspacePriority {
    #[serde(rename = "class")]
    pub class_name: String,
    pub nice: i32,
    pub background: bool,
    /// How many processes belong to it.
    pub procs: usize,
    /// Processes still at a lower class's nice after the class rose; only a restart lowers it.
    pub stuck: usize,
    /// The processes this pass left in Darwin background, so a later pass can take them out.
    pub background_pids: Vec<u32>,
}

/// `<meta>/cpu-priority.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriorityReport {
    pub at: u64,
    pub workspaces: BTreeMap<String, WorkspacePriority>,
}

/// What to renice and move in or out of Darwin background, and the report to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorityPlan {
    pub renice: Vec<(i32, Vec<u32>)>,
    pub to_background: Vec<u32>,
    pub to_foreground: Vec<u32>,
    pub report: PriorityReport,
}

/// What `plan_priority` reads.
#[derive(Debug, Clone, Copy)]
pub struct PlanInput<'a> {
    pub procs: &'a [EnvProc],
    /// Processes never touched, on top of the multiplexers and their ancestors (the overbridge server).
    pub extra_protected: &'a [u32],
    /// Each live workspace's target, in the order the pass walks them; a process of any other workspace is left alone.
    pub targets: &'a [(String, ClassTarget)],
    /// Every class's nice, to tell a nice this code set from one the user chose.
    pub class_nices: &'a [i32],
    pub previous: &'a BTreeMap<String, WorkspacePriority>,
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

/// What `owner` walks over.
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

/// Each process's workspace: the nearest ancestor-or-self that set `OVERBRIDGE_NAME` (a value that differs from its
/// parent's, not one it inherited), stopping at a protected process.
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

/// One workspace's share of a plan.
struct Walk<'a> {
    ws: &'a str,
    nice: i32,
    to_renice: Vec<u32>,
    to_background: Vec<u32>,
    to_foreground: Vec<u32>,
    entry: WorkspacePriority,
}

fn walk<'a>(
    input: &PlanInput<'_>,
    owners: &HashMap<u32, String>,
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
    let to_renice = procs
        .iter()
        .filter(|item| item.nice < target.nice)
        .map(|item| item.pid)
        .collect();
    let stuck = procs
        .iter()
        .filter(|item| item.nice > target.nice && input.class_nices.contains(&item.nice))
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
        nice: target.nice,
        to_renice,
        to_background,
        to_foreground,
        entry: WorkspacePriority {
            class_name: target.name.clone(),
            nice: target.nice,
            background,
            procs: procs.len(),
            stuck,
            background_pids,
        },
    }
}

/// What to renice and move in or out of Darwin background, and the report to keep.
#[must_use]
pub fn plan_priority(input: &PlanInput<'_>) -> PriorityPlan {
    let owners = workspace_of(
        input.procs,
        &protected_pids(input.procs, input.extra_protected),
    );
    let per_ws: Vec<Walk<'_>> = input
        .targets
        .iter()
        .map(|(ws, target)| walk(input, &owners, ws, target))
        .collect();

    // a workspace that had an entry but has no target now (its class is unknown) comes out of background: that is
    // reversible, where a guessed nice is not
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

    let mut nices: Vec<i32> = per_ws
        .iter()
        .filter(|item| !item.to_renice.is_empty())
        .map(|item| item.nice)
        .collect();
    nices.sort_unstable();
    nices.dedup();

    PriorityPlan {
        renice: nices
            .into_iter()
            .map(|nice| {
                let pids = per_ws
                    .iter()
                    .filter(|item| item.nice == nice)
                    .flat_map(|item| item.to_renice.iter().copied())
                    .collect();
                (nice, pids)
            })
            .collect(),
        to_background: per_ws
            .iter()
            .flat_map(|item| item.to_background.iter().copied())
            .collect(),
        to_foreground: per_ws
            .iter()
            .flat_map(|item| item.to_foreground.iter().copied())
            .chain(orphaned)
            .collect(),
        report: PriorityReport {
            at: input.now,
            workspaces: per_ws
                .into_iter()
                .map(|item| (item.ws.to_owned(), item.entry))
                .collect(),
        },
    }
}

/// What a pass reads from the config and the clock.
pub trait PriorityConfig {
    /// The root `config.yml`'s `cpu-priority`: false stops every pass.
    fn enabled(&self) -> bool;
    /// Each live workspace's class name, as its top cache last recorded it; a workspace with none yet is left out.
    fn classes(&self) -> Vec<(String, String)>;
    fn priority_classes(&self) -> Vec<PriorityClass>;
    fn policy(&self) -> BackgroundPolicy;
    fn now(&self) -> u64;
}

/// What a pass reads about the processes and the last report.
pub trait PriorityProcs {
    /// `None` when the process list cannot be read: the pass then changes nothing.
    fn procs(&self) -> Option<Vec<EnvProc>>;
    /// Processes to leave alone besides the multiplexers: the server.
    fn extra_protected(&self) -> Vec<u32>;
    fn previous(&self) -> PriorityReport;
}

/// What a pass changes.
pub trait PriorityEffects {
    /// Renice every thread of `pids` to `nice`.
    fn renice(&mut self, nice: i32, pids: &[u32]);
    /// `taskpolicy -b -p pid` (`true`) or `taskpolicy -B -p pid` (`false`).
    fn background(&mut self, pid: u32, on: bool);
    fn write(&mut self, report: &PriorityReport);
}

/// The effects of a pass, so a test can fake them: anything that has the three parts.
pub trait ApplyDeps: PriorityConfig + PriorityProcs + PriorityEffects {}

impl<Item: PriorityConfig + PriorityProcs + PriorityEffects> ApplyDeps for Item {}

/// Take every process an earlier pass put in Darwin background back out, and forget them. Only a recorded pid that is
/// still a workspace's process is touched, since a stale report can name a pid the OS has given to something else.
fn release(deps: &mut dyn ApplyDeps) -> Option<PriorityReport> {
    let procs = deps.procs()?;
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
            }
        }
    }
    let report = PriorityReport {
        at: deps.now(),
        workspaces: BTreeMap::new(),
    };
    deps.write(&report);
    Some(report)
}

/// One pass: renice and move each workspace's processes to its class, and record what was done. `None` when the
/// process list could not be read, so the last report (and its background pids) stays.
pub fn apply_priority(deps: &mut dyn ApplyDeps) -> Option<PriorityReport> {
    if !deps.enabled() {
        return release(deps);
    }
    let procs = deps.procs()?;
    let classes = deps.priority_classes();
    let targets: Vec<(String, ClassTarget)> = deps
        .classes()
        .into_iter()
        .map(|(ws, name)| (ws, class_target(&classes, &name)))
        .collect();
    let class_nices: Vec<i32> = class_targets(&classes)
        .iter()
        .map(|time| time.nice)
        .collect();
    let extra = deps.extra_protected();
    let previous = deps.previous();
    let plan = plan_priority(&PlanInput {
        procs: &procs,
        extra_protected: &extra,
        targets: &targets,
        class_nices: &class_nices,
        previous: &previous.workspaces,
        policy: deps.policy(),
        now: deps.now(),
    });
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
