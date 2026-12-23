//! Pure reads over a process list: which multiplexer session hosts a process, which workspace it belongs to,
//! and which processes are left by workspaces that are gone. Ports `src/proc-tree.ts`.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;

use crate::collate::locale_cmp;
use crate::model::ProcInfo;
use crate::parse::basename;

/// The variable every overbridge pane and agent starts with.
pub const ROOT_ENV: &str = "OVERBRIDGE_ROOT";
/// The variable naming a process's workspace.
pub const WORKSPACE_ENV: &str = "OVERBRIDGE_NAME";
/// The variable an orchestration agent starts with, naming its tab.
pub const ORCHESTRATION_ENV: &str = "OVERBRIDGE_TAB";

/// The tabs for work across workspaces (`ORCHESTRATION_TABS` in `src/orchestration.ts`).
const ORCHESTRATION_TABS: [&str; 7] = [
    "@root",
    "@work",
    "@prs",
    "@requests",
    "@local-review",
    "@perf",
    "@explore",
];

/// Whether the orchestration tab `name` runs an agent; the others show a pane.
#[must_use]
pub fn runs_agent(name: &str) -> bool {
    name == "@root"
}

/// Whether `name` is an orchestration tab, which no removal path may touch.
#[must_use]
pub fn is_orchestration_tab(name: &str) -> bool {
    ORCHESTRATION_TABS.contains(&name)
}

/// A multiplexer server: the process every pane of its session descends from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MuxHost {
    pub pid: u32,
    /// The session its command line names, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The executable the server runs, as its command line gives it.
    pub exe: String,
    pub elapsed_seconds: f64,
}

/// Processes by pid.
pub type ByPid<'a> = HashMap<u32, &'a ProcInfo>;

#[must_use]
pub fn by_pid_of(procs: &[ProcInfo]) -> ByPid<'_> {
    procs.iter().map(|proc| (proc.pid, proc)).collect()
}

const fn is_word(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// `(?:attach-session|new-session|attach|new)\b[^;]*?\s-[ts]\s+=?([^\s;]+)`, searched anywhere in `command`.
fn tmux_session(command: &str) -> Option<&str> {
    const KEYWORDS: [&str; 4] = ["attach-session", "new-session", "attach", "new"];
    for (start, _) in command.char_indices() {
        let tail = command.get(start..)?;
        for kw in KEYWORDS {
            let Some(after) = tail.strip_prefix(kw) else {
                continue;
            };
            if after.chars().next().is_some_and(is_word) {
                continue;
            }
            if let Some(found) = session_flag(after) {
                return Some(found);
            }
        }
    }
    None
}

/// `[^;]*?\s-[ts]\s+=?([^\s;]+)` anchored at the start of `after`.
fn session_flag(after: &str) -> Option<&str> {
    for (index, ch) in after.char_indices() {
        if ch.is_whitespace() {
            let rest = after.get(index.saturating_add(ch.len_utf8())..)?;
            if let Some(rest) = rest.strip_prefix('-')
                && let Some(rest) = rest.strip_prefix(['t', 's'])
                && rest.starts_with(char::is_whitespace)
                && let Some(name) = session_name(rest.trim_start())
            {
                return Some(name);
            }
        }
        if ch == ';' {
            return None;
        }
    }
    None
}

fn session_name(rest: &str) -> Option<&str> {
    let take = |text: &str| -> usize {
        text.find(|ch: char| ch.is_whitespace() || ch == ';')
            .unwrap_or(text.len())
    };
    if let Some(after_eq) = rest.strip_prefix('=') {
        let len = take(after_eq);
        if len > 0 {
            return after_eq.get(..len);
        }
    }
    let len = take(rest);
    if len > 0 { rest.get(..len) } else { None }
}

fn is_mux_server(proc: &ProcInfo) -> bool {
    proc.comm == "tmux" && proc.ppid == 1
}

/// The process as a multiplexer server, or `None`. A tmux server is the daemon, a child of init.
#[must_use]
pub fn mux_host_of(proc: &ProcInfo) -> Option<MuxHost> {
    if !is_mux_server(proc) {
        return None;
    }
    Some(MuxHost {
        pid: proc.pid,
        session: tmux_session(&proc.command).map(str::to_owned),
        exe: proc.command.split(' ').next().unwrap_or("").to_owned(),
        elapsed_seconds: proc.elapsed_seconds,
    })
}

/// `pid` and every ancestor, nearest first; stops at a loop or a missing parent.
#[must_use]
pub fn ancestry<'a>(by_pid: &ByPid<'a>, pid: u32) -> Vec<&'a ProcInfo> {
    let mut out: Vec<&ProcInfo> = Vec::new();
    let mut cur = by_pid.get(&pid).copied();
    while let Some(proc) = cur {
        if out.iter().any(|other| other.pid == proc.pid) {
            break;
        }
        out.push(proc);
        cur = by_pid.get(&proc.ppid).copied();
    }
    out
}

/// The multiplexer server `pid` runs under, if any.
#[must_use]
pub fn host_of(by_pid: &ByPid<'_>, pid: u32) -> Option<MuxHost> {
    ancestry(by_pid, pid).into_iter().find_map(mux_host_of)
}

/// Whether the process started with `OVERBRIDGE_ROOT` set to `root`.
#[must_use]
pub fn in_root(proc: &ProcInfo, root: &str) -> bool {
    proc.env.get(ROOT_ENV).is_some_and(|value| value == root)
}

fn ends_with_program(word: &str) -> bool {
    word.ends_with("cli.ts") || word.ends_with("overbridge")
}

/// What follows `^(?:\S+\s+)?\S*(?:cli\.ts|overbridge)\s+`, for each way the prefix can match, first choice first.
fn after_program(command: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let Some(first_end) = command.find(char::is_whitespace) else {
        return out;
    };
    let first = command.get(..first_end).unwrap_or("");
    let rest = command.get(first_end..).unwrap_or("").trim_start();
    if let Some(second_end) = rest.find(char::is_whitespace)
        && ends_with_program(rest.get(..second_end).unwrap_or(""))
    {
        out.push(rest.get(second_end..).unwrap_or("").trim_start());
    }
    if ends_with_program(first) {
        out.push(rest);
    }
    out
}

/// `(?:sidebar|top|diff)\b.*?\s--ws\s+(\S+)` anchored at the start of `rest`.
fn pane_workspace(rest: &str) -> Option<&str> {
    let after = ["sidebar", "top", "diff"].iter().find_map(|kw| {
        let after = rest.strip_prefix(kw)?;
        (!after.chars().next().is_some_and(is_word)).then_some(after)
    })?;
    for (index, ch) in after.char_indices() {
        if ch.is_whitespace()
            && let Some(tail) = after
                .get(index.saturating_add(ch.len_utf8())..)
                .and_then(|text| text.strip_prefix("--ws"))
            && tail.starts_with(char::is_whitespace)
        {
            let word = tail.trim_start();
            let end = word.find(char::is_whitespace).unwrap_or(word.len());
            if end > 0 {
                return word.get(..end);
            }
        }
        // the pattern's `.*?` does not cross a line terminator
        if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            return None;
        }
    }
    None
}

/// `claude\s+([^\s-]\S*)` anchored at the start of `rest`.
fn agent_workspace(rest: &str) -> Option<&str> {
    let after = rest.strip_prefix("claude")?;
    if !after.starts_with(char::is_whitespace) {
        return None;
    }
    let word = after.trim_start();
    if word.is_empty() || word.starts_with('-') {
        return None;
    }
    let end = word.find(char::is_whitespace).unwrap_or(word.len());
    word.get(..end)
}

fn command_workspace(command: &str) -> Option<&str> {
    if !command.contains("cli.ts") && !command.contains("overbridge") {
        return None;
    }
    let rests = after_program(command);
    rests
        .iter()
        .find_map(|rest| pane_workspace(rest))
        .or_else(|| rests.iter().find_map(|rest| agent_workspace(rest)))
}

/// The workspace a process names for itself: one it set in `OVERBRIDGE_NAME` (not inherited), or one its pane command names.
fn own_workspace(proc: &ProcInfo, parent: Option<&ProcInfo>) -> Option<String> {
    if let Some(name) = proc.env.get(WORKSPACE_ENV)
        && parent.and_then(|other| other.env.get(WORKSPACE_ENV)) != Some(name)
    {
        return Some(name.clone());
    }
    command_workspace(&proc.command).map(str::to_owned)
}

/// Each process's workspace: the nearest ancestor-or-self that names one, stopping at a multiplexer server. An
/// empty `OVERBRIDGE_NAME` (the server, an orchestration agent) names none and stops the walk.
#[must_use]
pub fn workspace_owners(procs: &[ProcInfo]) -> HashMap<u32, String> {
    let by_pid = by_pid_of(procs);
    let owner_of = |pid: u32| -> Option<String> {
        for ancestor in ancestry(&by_pid, pid) {
            if is_mux_server(ancestor) {
                return None;
            }
            if let Some(ws) = own_workspace(ancestor, by_pid.get(&ancestor.ppid).copied()) {
                return Some(ws).filter(|name| !name.is_empty());
            }
        }
        None
    };
    procs
        .iter()
        .filter_map(|proc| owner_of(proc.pid).map(|ws| (proc.pid, ws)))
        .collect()
}

/// Input to `live_host_of`.
#[derive(Debug, Clone, Copy)]
pub struct LiveHostInput<'a> {
    pub procs: &'a [ProcInfo],
    pub root: &'a str,
    pub session: &'a str,
}

/// The live session's server: the tmux server of `session` that runs this root's panes.
#[must_use]
pub fn live_host_of(input: &LiveHostInput<'_>) -> Option<MuxHost> {
    let by_pid = by_pid_of(input.procs);
    input
        .procs
        .iter()
        .filter(|proc| in_root(proc, input.root))
        .filter_map(|proc| host_of(&by_pid, proc.pid))
        .find(|host| host.session.as_deref() == Some(input.session))
}

/// Whether the process belongs to `root`: its own `OVERBRIDGE_ROOT`, else its nearest ancestor's. macOS hides a
/// system binary's environment from `ps`, so a `sleep` under a workspace process carries none of its own.
fn under_root(by_pid: &ByPid<'_>, proc: &ProcInfo, root: &str) -> bool {
    ancestry(by_pid, proc.pid)
        .into_iter()
        .find_map(|left| left.env.get(ROOT_ENV))
        .is_some_and(|value| value == root)
}

/// Input to `orphan_procs`.
#[derive(Clone, Copy)]
pub struct OrphanInput<'a> {
    pub procs: &'a [ProcInfo],
    /// Only processes of this root count.
    pub root: &'a str,
    /// Every workspace state lists, removing and iceboxed ones too.
    pub known: &'a HashSet<String>,
    /// Whether the folder holds a workspace.
    pub holds_workspace: &'a dyn Fn(&str) -> bool,
    /// Never listed: the caller and its ancestors.
    pub keep: &'a HashSet<u32>,
}

impl std::fmt::Debug for OrphanInput<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("OrphanInput")
            .field("root", &self.root)
            .field("procs", &self.procs.len())
            .finish_non_exhaustive()
    }
}

/// The processes of one gone workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Orphans {
    pub ws: String,
    pub pids: Vec<u32>,
}

/// Processes left by workspaces that are gone (no state entry, no folder). Orchestration tabs never count.
/// Groups come sorted by workspace name as `localeCompare` orders them.
#[must_use]
pub fn orphan_procs(input: &OrphanInput<'_>) -> Vec<Orphans> {
    let owners = workspace_owners(input.procs);
    let by_pid = by_pid_of(input.procs);
    let gone = |ws: &str| {
        !ws.starts_with('@') && !input.known.contains(ws) && !(input.holds_workspace)(ws)
    };
    let mut by_ws: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for proc in input.procs {
        if !under_root(&by_pid, proc, input.root) || input.keep.contains(&proc.pid) {
            continue;
        }
        if let Some(ws) = owners.get(&proc.pid).filter(|ws| gone(ws)) {
            by_ws.entry(ws.clone()).or_default().push(proc.pid);
        }
    }
    let mut orphans: Vec<Orphans> = by_ws
        .into_iter()
        .map(|(ws, pids)| Orphans { ws, pids })
        .collect();
    orphans.sort_by(|left, right| locale_cmp(&left.ws, &right.ws));
    orphans
}

/// Input to `workspace_pids`.
#[derive(Debug, Clone, Copy)]
pub struct WorkspacePidsInput<'a> {
    pub procs: &'a [ProcInfo],
    pub root: &'a str,
    pub ws: &'a str,
    /// Never listed: the caller and its ancestors.
    pub keep: &'a HashSet<u32>,
}

/// Every process of `root` that belongs to `ws`, apart from `keep`.
#[must_use]
pub fn workspace_pids(input: &WorkspacePidsInput<'_>) -> Vec<u32> {
    let owners = workspace_owners(input.procs);
    let by_pid = by_pid_of(input.procs);
    input
        .procs
        .iter()
        .filter(|proc| {
            under_root(&by_pid, proc, input.root)
                && !input.keep.contains(&proc.pid)
                && owners.get(&proc.pid).is_some_and(|owner| owner == input.ws)
        })
        .map(|proc| proc.pid)
        .collect()
}

/// The executable name of a command line, for display.
#[must_use]
pub fn exe_name(command: &str) -> &str {
    basename(command.split(' ').next().unwrap_or(""))
}
