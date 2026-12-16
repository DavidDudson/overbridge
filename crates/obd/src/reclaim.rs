//! The reclaimer's decision, pure.
//!
//! A workspace that alone holds most of the machine's CPU or memory for several passes
//! in a row loses its heavy process trees (builds, test runs, bundlers), never the agent, the multiplexer, overbridge or
//! an orchestration tab. Ports `src/reclaim.ts`.

use std::collections::BTreeMap;

use ob_proc::parse::basename;
use ob_proc::usage::{GroupKind, ProcNode, UsageGroup};
use serde::{Deserialize, Serialize};

use crate::pressure::MachineConfig;

/// Passes run every 20 s: samples closer than this are one observation.
pub const MIN_GAP_MS: f64 = 10_000.0;
/// A streak older than this has lapsed.
pub const MAX_GAP_MS: f64 = 60_000.0;

/// Programs that compile or bundle code or run a test suite (`HEAVY_PROGRAMS` in `src/heavy.ts`).
const HEAVY_PROGRAMS: [&str; 19] = [
    "ng",
    "ngc",
    "ng-packagr",
    "nx",
    "tsc",
    "vue-tsc",
    "karma",
    "cypress",
    "playwright",
    "webpack",
    "vite",
    "esbuild",
    "rollup",
    "rspack",
    "turbo",
    "storybook",
    "vitest",
    "jest",
    "bun test",
];

const INTERPRETERS: [&str; 4] = ["node", "nodejs", "bun", "deno"];

/// Programs that are never a heavy root: the agent, overbridge, the multiplexer. They are walked through, since a
/// check's build runs below `overbridge check`.
const PROTECTED: [&str; 6] = ["claude", "agy", "overbridge", "ws", "tmux", "zellij"];

/// Why a workspace was reclaimed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReclaimReason {
    Cpu,
    Memory,
}

impl ReclaimReason {
    /// The word history records and messages use.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
        }
    }
}

/// The `reclaim` block of the root config.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReclaimConfig {
    pub enabled: bool,
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub samples: u32,
    pub grace_seconds: u64,
    pub machine: MachineConfig,
}

/// How many passes in a row a workspace has been over a limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Streak {
    pub cpu: u32,
    pub mem: u32,
}

/// `<meta>/reclaim.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReclaimState {
    pub at: f64,
    pub streaks: BTreeMap<String, Streak>,
}

/// The top of one heavy tree: everything below it goes with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HeavyRoot {
    pub pid: u32,
    pub label: String,
    /// Processes in the tree, the root included.
    pub procs: usize,
    /// Every pid in the tree, children before parents.
    pub pids: Vec<u32>,
}

/// A workspace over a limit for long enough.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hog {
    pub ws: String,
    pub reason: ReclaimReason,
    /// The workspace's share of the machine's CPU (all cores = 100) and memory.
    pub cpu_percent: f64,
    pub mem_percent: f64,
    pub roots: Vec<HeavyRoot>,
}

/// The machine the shares are measured against.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Machine {
    pub cores: u32,
    pub mem_kb: f64,
}

/// A kilobyte count as a float; a count past what 32 bits hold (4 TB) saturates, which no machine reaches.
pub(crate) fn kb(count: u64) -> f64 {
    u32::try_from(count).map_or_else(|_| f64::from(u32::MAX), f64::from)
}

/// `stem`: the file name without a script extension (`.js`, `.cjs`, `.mts` ...).
fn stem(word: &str) -> &str {
    let name = basename(word);
    [".js", ".cjs", ".mjs", ".ts", ".cts", ".mts"]
        .iter()
        .find_map(|ext| name.strip_suffix(ext))
        .unwrap_or(name)
}

/// The program a process label runs: the executable, or for an interpreter the script it runs (`node nx.js run` is
/// `nx`; `bun test`).
#[must_use]
pub fn program_of(label: &str) -> Option<String> {
    let mut words = label.split_whitespace();
    let first = stem(words.next()?);
    if !INTERPRETERS.contains(&first) {
        return Some(first.to_owned());
    }
    let script = words.find(|left| !left.starts_with('-'))?;
    if first == "bun" && script == "test" {
        return Some("bun test".to_owned());
    }
    Some(stem(script).to_owned())
}

fn program_or_comm(node: &ProcNode) -> String {
    program_of(&node.label).unwrap_or_else(|| node.comm.clone())
}

/// Whether a process is a build or test tool, and not something that must outlive the reclaim.
#[must_use]
pub fn is_heavy_proc(node: &ProcNode) -> bool {
    let program = program_or_comm(node);
    !PROTECTED.contains(&program.as_str())
        && (HEAVY_PROGRAMS.contains(&program.as_str()) || program == "ngcc")
}

/// Whether a process is the agent, overbridge or a multiplexer.
#[must_use]
pub fn is_protected(node: &ProcNode) -> bool {
    PROTECTED.contains(&program_or_comm(node).as_str())
}

/// Children before parents; a protected process is left out, but what runs below it is still walked.
#[must_use]
pub fn subtree(node: &ProcNode) -> Vec<u32> {
    node.children
        .iter()
        .flat_map(subtree)
        .chain((!is_protected(node)).then_some(node.pid))
        .collect()
}

fn roots_below(node: &ProcNode) -> Vec<HeavyRoot> {
    if is_heavy_proc(node) {
        let pids = subtree(node);
        return vec![HeavyRoot {
            pid: node.pid,
            label: node.label.clone(),
            procs: pids.len(),
            pids,
        }];
    }
    node.children.iter().flat_map(roots_below).collect()
}

/// The topmost heavy process of each tree in the group.
#[must_use]
pub fn heavy_roots(group: &UsageGroup) -> Vec<HeavyRoot> {
    group.roots.iter().flat_map(roots_below).collect()
}

/// Input to `plan_reclaim`.
#[derive(Debug, Clone, Copy)]
pub struct ReclaimInput<'a> {
    pub groups: &'a [UsageGroup],
    pub machine: Machine,
    /// False when the sample had no earlier one to measure CPU against: only memory counts then.
    pub cpu_measured: bool,
    pub config: &'a ReclaimConfig,
    pub state: &'a ReclaimState,
    pub now: f64,
}

/// The state to keep and the workspaces to act on.
#[derive(Debug, Clone, PartialEq)]
pub struct ReclaimPlan {
    pub state: ReclaimState,
    pub hogs: Vec<Hog>,
}

/// A workspace's CPU share of the machine (per core) and its memory share, in percent.
fn shares_of(group: &UsageGroup, index: &ReclaimInput<'_>) -> (f64, f64) {
    let cpu = if index.cpu_measured {
        group.cpu_percent / f64::from(index.machine.cores.max(1))
    } else {
        0.0
    };
    let mem = if index.machine.mem_kb > 0.0 {
        kb(group.rss_kb) / index.machine.mem_kb * 100.0
    } else {
        0.0
    };
    (cpu, mem)
}

/// The streak after one more sample: a share over its limit extends it, anything else ends it.
fn streak_after(before: Streak, cpu: f64, mem: f64, config: &ReclaimConfig) -> Streak {
    Streak {
        cpu: if cpu > config.cpu_percent {
            before.cpu + 1
        } else {
            0
        },
        mem: if mem > config.memory_percent {
            before.mem + 1
        } else {
            0
        },
    }
}

const fn reason_of(streak: Streak, config: &ReclaimConfig) -> Option<ReclaimReason> {
    if streak.cpu >= config.samples {
        Some(ReclaimReason::Cpu)
    } else if streak.mem >= config.samples {
        Some(ReclaimReason::Memory)
    } else {
        None
    }
}

/// The workspace to act on, when its streak reached the limit and a heavy tree is running in it.
fn hog_of(
    group: &UsageGroup,
    streak: Streak,
    shares: (f64, f64),
    config: &ReclaimConfig,
) -> Option<Hog> {
    let reason = reason_of(streak, config)?;
    let roots = heavy_roots(group);
    (!roots.is_empty()).then(|| Hog {
        ws: group.name.clone(),
        reason,
        cpu_percent: shares.0,
        mem_percent: shares.1,
        roots,
    })
}

/// The streaks carried over from the last pass: none when it was too long ago to say anything about now.
fn carried_streaks(index: &ReclaimInput<'_>, gap: f64) -> BTreeMap<String, Streak> {
    // a streak from before the server stopped, or from a long gap, says nothing about now
    if index.state.at > 0.0 && gap > MAX_GAP_MS {
        return BTreeMap::new();
    }
    index.state.streaks.clone()
}

/// One pass: each workspace's streaks, and the ones whose streak reached `samples` while a heavy tree is running.
#[must_use]
pub fn plan_reclaim(index: &ReclaimInput<'_>) -> ReclaimPlan {
    let gap = index.now - index.state.at;
    // a call made right after another (a manual `apply`) is not another timed observation
    if index.state.at > 0.0 && gap < MIN_GAP_MS {
        return ReclaimPlan {
            state: index.state.clone(),
            hogs: Vec::new(),
        };
    }
    let previous = carried_streaks(index, gap);
    let mut streaks = BTreeMap::new();
    let mut hogs = Vec::new();

    // an orchestration tab, the session, the server and strays are not workspaces: nothing of theirs is ever ended here
    for group in index
        .groups
        .iter()
        .filter(|guard| guard.kind == GroupKind::Workspace)
    {
        let shares = shares_of(group, index);
        let before = previous.get(&group.name).copied().unwrap_or_default();
        let streak = streak_after(before, shares.0, shares.1, index.config);
        if let Some(hog) = hog_of(group, streak, shares, index.config) {
            // the next pass starts counting again
            hogs.push(hog);
        } else if streak.cpu > 0 || streak.mem > 0 {
            streaks.insert(group.name.clone(), streak);
        }
    }

    ReclaimPlan {
        state: ReclaimState {
            at: index.now,
            streaks,
        },
        hogs,
    }
}

/// What the agent is told, as one line: what happened and what to do instead.
#[must_use]
pub fn reclaim_message(headers: &Hog, samples: u32, pass_seconds: u32) -> String {
    let what = match headers.reason {
        ReclaimReason::Cpu => format!("{}% of the machine's CPU", headers.cpu_percent.round()),
        ReclaimReason::Memory => {
            format!("{}% of the machine's memory", headers.mem_percent.round())
        }
    };
    let killed = headers
        .roots
        .iter()
        .take(3)
        .map(|reply| clip(&reply.label, 80))
        .collect::<Vec<_>>()
        .join("; ");
    let procs: usize = headers.roots.iter().map(|reply| reply.procs).sum();
    format!(
        "overbridge reclaimed this machine: this workspace alone held {what} for {}s, so overbridge force-stopped its build/test processes ({procs} processes: {killed}). Do not rerun it locally. Push and use CI for the result (overbridge pr checks), or ask the user with AskUserQuestion for permission to rerun it.",
        samples.saturating_mul(pass_seconds)
    )
}

/// The first `max` UTF-16 units of `text`, as `String.slice(0, max)` cuts (never inside a character).
#[must_use]
pub fn clip(text: &str, max: usize) -> String {
    let mut units = 0;
    text.chars()
        .take_while(|item| {
            units += item.len_utf16();
            units <= max
        })
        .collect()
}
