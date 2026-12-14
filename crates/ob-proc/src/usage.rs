//! The usage view's model: every process of a workspaces root grouped by what it belongs to, with CPU and
//! memory totals and the process tree under each. Pure. Ports `src/proc-usage.ts`.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::collate::locale_cmp;
use crate::model::ProcInfo;
use crate::parse::basename;
use crate::tree::{
    ByPid, MuxHost, ORCHESTRATION_ENV, ancestry, by_pid_of, host_of, in_root, mux_host_of,
    workspace_owners,
};

/// What a group of processes belongs to, in the order the view lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupKind {
    Stray,
    Gone,
    Workspace,
    Orchestration,
    Session,
    Server,
}

/// A running subagent, shown under its workspace's agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentNode {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub started_ms: f64,
}

/// One process and the processes it started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcNode {
    pub pid: u32,
    pub comm: String,
    /// The command line, shortened for a terminal row.
    pub label: String,
    pub cpu_percent: f64,
    pub rss_kb: u64,
    pub elapsed_seconds: f64,
    pub children: Vec<Self>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageGroup {
    pub name: String,
    pub kind: GroupKind,
    pub cpu_percent: f64,
    pub rss_kb: u64,
    pub procs: usize,
    pub roots: Vec<ProcNode>,
    pub subagents: Vec<SubagentNode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSnapshot {
    pub at: f64,
    #[serde(default)]
    pub groups: Vec<UsageGroup>,
    /// Every sampled process's CPU seconds, so the next sample can turn the difference into a CPU share.
    pub cpu_seconds: BTreeMap<String, f64>,
}

/// Input to `usage_snapshot`.
#[derive(Clone, Copy)]
pub struct UsageInput<'a> {
    pub procs: &'a [ProcInfo],
    pub root: &'a str,
    pub server_pid: Option<u32>,
    /// The multiplexer server the live session runs in; another server running this root's panes is a stray.
    pub live_host: Option<u32>,
    /// Every workspace state lists.
    pub known: &'a HashSet<String>,
    pub subagents: &'a dyn Fn(&str) -> Vec<SubagentNode>,
    /// The last snapshot, for CPU shares from the CPU seconds used since.
    pub previous: Option<&'a UsageSnapshot>,
    pub now: f64,
}

impl std::fmt::Debug for UsageInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UsageInput")
            .field("root", &self.root)
            .field("procs", &self.procs.len())
            .finish_non_exhaustive()
    }
}

const LABEL_MAX: usize = 160;

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `/\S*\/node_modules\/\S*\/([^/\s]+)/g` replaced by its capture, within one whitespace-free word.
fn collapse_node_modules(word: &str) -> String {
    const NM: &str = "/node_modules/";
    let mut out = String::new();
    let mut pos = 0;
    while let Some(tail) = word.get(pos..) {
        let found = (0..tail.len())
            .rev()
            .filter(|m| tail.get(*m..).is_some_and(|t| t.starts_with(NM)))
            .find_map(|m| {
                let r = tail.get(m + NM.len()..)?;
                let j = r
                    .char_indices()
                    .rev()
                    .find(|(j, c)| {
                        *c == '/'
                            && r.get(j + 1..)
                                .is_some_and(|n| !n.is_empty() && !n.starts_with('/'))
                    })
                    .map(|(j, _)| j)?;
                let seg_start = j + 1;
                let seg = r.get(seg_start..)?;
                let seg_len = seg.find('/').unwrap_or(seg.len());
                Some((m + NM.len() + seg_start + seg_len, seg.get(..seg_len)?))
            });
        if let Some((end, capture)) = found {
            out.push_str(capture);
            pos += end;
        } else {
            out.push_str(tail);
            break;
        }
    }
    out
}

/// A command line shortened for a row: a long executable path becomes its name. Control characters are dropped,
/// since a terminal would run them.
#[must_use]
pub fn short_label(command: &str) -> String {
    let is_control = |c: char| matches!(c as u32, 0..=0x1f | 0x7f..=0x9f);
    let clean: std::borrow::Cow<'_, str> = if command.chars().any(is_control) {
        command
            .chars()
            .filter(|c| !is_control(*c))
            .collect::<String>()
            .into()
    } else {
        command.into()
    };
    let exe = clean.split(' ').next().unwrap_or("");
    let joined = format!("{}{}", basename(exe), clean.get(exe.len()..).unwrap_or(""));
    let text = if joined.contains("/node_modules/") {
        joined
            .split(' ')
            .map(collapse_node_modules)
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        joined
    };
    if utf16_len(&text) <= LABEL_MAX {
        return text;
    }
    let mut kept = String::new();
    let mut units = 0;
    for c in text.chars() {
        units += c.len_utf16();
        if units > LABEL_MAX - 1 {
            break;
        }
        kept.push(c);
    }
    kept.push('…');
    kept
}

/// The CPU share each process used since `previous`: the CPU seconds it gained over the wall time. A process that
/// was not in `previous` (or a first sample) keeps the share `ps` reported.
#[must_use]
pub fn cpu_shares(
    procs: &[ProcInfo],
    previous: Option<&UsageSnapshot>,
    now: f64,
) -> HashMap<u32, f64> {
    let wall = previous.map_or(0.0, |p| (now - p.at) / 1000.0);
    procs
        .iter()
        .map(|p| {
            let before = previous
                .and_then(|s| s.cpu_seconds.get(&p.pid.to_string()))
                .copied();
            let share = match before {
                Some(b) if wall > 0.0 && p.cpu_seconds >= b => ((p.cpu_seconds - b) / wall) * 100.0,
                _ => p.cpu_percent,
            };
            (p.pid, share)
        })
        .collect()
}

struct GroupContext<'a> {
    owners: &'a HashMap<u32, String>,
    root_hosts: &'a HashSet<u32>,
    input: &'a UsageInput<'a>,
}

fn group_of(
    p: &ProcInfo,
    chain: &[&ProcInfo],
    ctx: &GroupContext<'_>,
) -> Option<(String, GroupKind)> {
    let host_at = chain.iter().position(|a| mux_host_of(a).is_some());
    let host: Option<MuxHost> = host_at
        .and_then(|i| chain.get(i))
        .and_then(|a| mux_host_of(a));
    let below = chain.get(..host_at.unwrap_or(chain.len())).unwrap_or(&[]);
    let ours = (host_at == Some(0) && ctx.root_hosts.contains(&p.pid))
        || below.iter().any(|a| in_root(a, ctx.input.root));

    if let (Some(h), Some(live)) = (&host, ctx.input.live_host)
        && h.pid != live
        && ours
    {
        return Some((
            format!(
                "stray tmux {} ({})",
                h.session.as_deref().unwrap_or("?"),
                h.pid
            ),
            GroupKind::Stray,
        ));
    }

    if let Some(ws) = ctx.owners.get(&p.pid)
        && ours
    {
        if ws.starts_with('@') {
            return Some((ws.clone(), GroupKind::Orchestration));
        }
        let kind = if ctx.input.known.contains(ws) {
            GroupKind::Workspace
        } else {
            GroupKind::Gone
        };
        return Some((ws.clone(), kind));
    }

    // an orchestration agent blanks OVERBRIDGE_NAME, so its tab comes from the variable it starts with
    let tab = below
        .iter()
        .filter_map(|a| a.env.get(ORCHESTRATION_ENV))
        .find(|t| t.starts_with('@'));
    if let Some(tab) = tab
        && ours
    {
        return Some((tab.clone(), GroupKind::Orchestration));
    }

    if let Some(server) = ctx.input.server_pid
        && chain.iter().any(|a| a.pid == server)
    {
        return Some(("server".to_owned(), GroupKind::Server));
    }

    if ours && host.is_some_and(|h| Some(h.pid) == ctx.input.live_host) {
        return Some(("session tmux".to_owned(), GroupKind::Session));
    }

    None
}

fn node_of(
    p: &ProcInfo,
    members: &HashSet<u32>,
    kids: &HashMap<u32, Vec<&ProcInfo>>,
    shares: &HashMap<u32, f64>,
) -> ProcNode {
    ProcNode {
        pid: p.pid,
        comm: p.comm.clone(),
        label: short_label(&p.command),
        cpu_percent: shares.get(&p.pid).copied().unwrap_or(0.0),
        rss_kb: p.rss_kb,
        elapsed_seconds: p.elapsed_seconds,
        children: kids.get(&p.pid).map_or_default(|list| {
            list.iter()
                .filter(|c| members.contains(&c.pid))
                .map(|c| node_of(c, members, kids, shares))
                .collect()
        }),
    }
}

fn root_hosts(procs: &[ProcInfo], by_pid: &ByPid<'_>, root: &str) -> HashSet<u32> {
    procs
        .iter()
        .filter(|p| in_root(p, root))
        .filter_map(|p| host_of(by_pid, p.pid))
        .map(|h| h.pid)
        .collect()
}

/// The usage snapshot: groups by kind (strays and gone workspaces first, as they need action), then by CPU.
#[must_use]
pub fn usage_snapshot(input: &UsageInput<'_>) -> UsageSnapshot {
    let by_pid = by_pid_of(input.procs);
    let owners = workspace_owners(input.procs);
    let shares = cpu_shares(input.procs, input.previous, input.now);
    let hosts = root_hosts(input.procs, &by_pid, input.root);
    let ctx = GroupContext {
        owners: &owners,
        root_hosts: &hosts,
        input,
    };

    let mut order: Vec<(GroupKind, String)> = Vec::new();
    let mut placed: HashMap<(GroupKind, String), Vec<&ProcInfo>> = HashMap::new();
    for p in input.procs {
        if let Some((name, kind)) = group_of(p, &ancestry(&by_pid, p.pid), &ctx) {
            let key = (kind, name);
            placed.entry(key.clone()).or_insert_with(|| {
                order.push(key.clone());
                Vec::new()
            });
            if let Some(list) = placed.get_mut(&key) {
                list.push(p);
            }
        }
    }

    let mut groups: Vec<UsageGroup> = order
        .into_iter()
        .filter_map(|key| {
            let procs = placed.remove(&key)?;
            let members: HashSet<u32> = procs.iter().map(|p| p.pid).collect();
            let mut kids: HashMap<u32, Vec<&ProcInfo>> = HashMap::new();
            for p in &procs {
                kids.entry(p.ppid).or_default().push(p);
            }
            let (kind, name) = key;
            Some(UsageGroup {
                cpu_percent: procs
                    .iter()
                    .fold(0.0, |t, p| t + shares.get(&p.pid).copied().unwrap_or(0.0)),
                rss_kb: procs.iter().map(|p| p.rss_kb).sum(),
                procs: procs.len(),
                roots: procs
                    .iter()
                    .filter(|p| !members.contains(&p.ppid))
                    .map(|p| node_of(p, &members, &kids, &shares))
                    .collect(),
                subagents: if kind == GroupKind::Workspace {
                    (input.subagents)(&name)
                } else {
                    Vec::new()
                },
                name,
                kind,
            })
        })
        .collect();

    groups.sort_by(|a, b| {
        (a.kind as u8)
            .cmp(&(b.kind as u8))
            .then_with(|| {
                b.cpu_percent
                    .partial_cmp(&a.cpu_percent)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| locale_cmp(&a.name, &b.name))
    });

    UsageSnapshot {
        at: input.now,
        groups,
        cpu_seconds: input
            .procs
            .iter()
            .map(|p| (p.pid.to_string(), p.cpu_seconds))
            .collect(),
    }
}
