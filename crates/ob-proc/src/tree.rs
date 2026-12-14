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
    procs.iter().map(|p| (p.pid, p)).collect()
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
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
    for (i, c) in after.char_indices() {
        if c.is_whitespace() {
            let rest = after.get(i + c.len_utf8()..)?;
            if let Some(rest) = rest.strip_prefix('-')
                && let Some(rest) = rest.strip_prefix(['t', 's'])
                && rest.starts_with(char::is_whitespace)
                && let Some(name) = session_name(rest.trim_start())
            {
                return Some(name);
            }
        }
        if c == ';' {
            return None;
        }
    }
    None
}

fn session_name(rest: &str) -> Option<&str> {
    let take = |s: &str| -> usize {
        s.find(|c: char| c.is_whitespace() || c == ';')
            .unwrap_or(s.len())
    };
    if let Some(after_eq) = rest.strip_prefix('=') {
        let n = take(after_eq);
        if n > 0 {
            return after_eq.get(..n);
        }
    }
    let n = take(rest);
    if n > 0 { rest.get(..n) } else { None }
}

fn is_mux_server(p: &ProcInfo) -> bool {
    p.comm == "tmux" && p.ppid == 1
}

/// The process as a multiplexer server, or `None`. A tmux server is the daemon, a child of init.
#[must_use]
pub fn mux_host_of(p: &ProcInfo) -> Option<MuxHost> {
    if !is_mux_server(p) {
        return None;
    }
    Some(MuxHost {
        pid: p.pid,
        session: tmux_session(&p.command).map(str::to_owned),
        exe: p.command.split(' ').next().unwrap_or("").to_owned(),
        elapsed_seconds: p.elapsed_seconds,
    })
}

/// `pid` and every ancestor, nearest first; stops at a loop or a missing parent.
#[must_use]
pub fn ancestry<'a>(by_pid: &ByPid<'a>, pid: u32) -> Vec<&'a ProcInfo> {
    let mut out: Vec<&ProcInfo> = Vec::new();
    let mut cur = by_pid.get(&pid).copied();
    while let Some(p) = cur {
        if out.iter().any(|q| q.pid == p.pid) {
            break;
        }
        out.push(p);
        cur = by_pid.get(&p.ppid).copied();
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
pub fn in_root(p: &ProcInfo, root: &str) -> bool {
    p.env.get(ROOT_ENV).is_some_and(|v| v == root)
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
    for (i, c) in after.char_indices() {
        if c.is_whitespace()
            && let Some(tail) = after
                .get(i + c.len_utf8()..)
                .and_then(|t| t.strip_prefix("--ws"))
            && tail.starts_with(char::is_whitespace)
        {
            let word = tail.trim_start();
            let end = word.find(char::is_whitespace).unwrap_or(word.len());
            if end > 0 {
                return word.get(..end);
            }
        }
        // the pattern's `.*?` does not cross a line terminator
        if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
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
        .find_map(|r| pane_workspace(r))
        .or_else(|| rests.iter().find_map(|r| agent_workspace(r)))
}

/// The workspace a process names for itself: one it set in `OVERBRIDGE_NAME` (not inherited), or one its pane command names.
fn own_workspace(p: &ProcInfo, parent: Option<&ProcInfo>) -> Option<String> {
    if let Some(name) = p.env.get(WORKSPACE_ENV)
        && parent.and_then(|q| q.env.get(WORKSPACE_ENV)) != Some(name)
    {
        return Some(name.clone());
    }
    command_workspace(&p.command).map(str::to_owned)
}

/// Each process's workspace: the nearest ancestor-or-self that names one, stopping at a multiplexer server. An
/// empty `OVERBRIDGE_NAME` (the server, an orchestration agent) names none and stops the walk.
#[must_use]
pub fn workspace_owners(procs: &[ProcInfo]) -> HashMap<u32, String> {
    let by_pid = by_pid_of(procs);
    let owner_of = |pid: u32| -> Option<String> {
        for a in ancestry(&by_pid, pid) {
            if is_mux_server(a) {
                return None;
            }
            if let Some(ws) = own_workspace(a, by_pid.get(&a.ppid).copied()) {
                return if ws.is_empty() { None } else { Some(ws) };
            }
        }
        None
    };
    procs
        .iter()
        .filter_map(|p| owner_of(p.pid).map(|ws| (p.pid, ws)))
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
        .filter(|p| in_root(p, input.root))
        .filter_map(|p| host_of(&by_pid, p.pid))
        .find(|h| h.session.as_deref() == Some(input.session))
}

/// Whether the process belongs to `root`: its own `OVERBRIDGE_ROOT`, else its nearest ancestor's. macOS hides a
/// system binary's environment from `ps`, so a `sleep` under a workspace process carries none of its own.
fn under_root(by_pid: &ByPid<'_>, p: &ProcInfo, root: &str) -> bool {
    ancestry(by_pid, p.pid)
        .into_iter()
        .find_map(|a| a.env.get(ROOT_ENV))
        .is_some_and(|v| v == root)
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
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrphanInput")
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
    for p in input.procs {
        if !under_root(&by_pid, p, input.root) || input.keep.contains(&p.pid) {
            continue;
        }
        if let Some(ws) = owners.get(&p.pid).filter(|ws| gone(ws)) {
            by_ws.entry(ws.clone()).or_default().push(p.pid);
        }
    }
    let mut orphans: Vec<Orphans> = by_ws
        .into_iter()
        .map(|(ws, pids)| Orphans { ws, pids })
        .collect();
    orphans.sort_by(|a, b| locale_cmp(&a.ws, &b.ws));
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
        .filter(|p| {
            under_root(&by_pid, p, input.root)
                && !input.keep.contains(&p.pid)
                && owners.get(&p.pid).is_some_and(|w| w == input.ws)
        })
        .map(|p| p.pid)
        .collect()
}

/// The executable name of a command line, for display.
#[must_use]
pub fn exe_name(command: &str) -> &str {
    basename(command.split(' ').next().unwrap_or(""))
}
