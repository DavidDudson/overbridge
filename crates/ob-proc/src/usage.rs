use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::collate::locale_cmp;
use crate::model::ProcInfo;
use crate::parse::basename;
use crate::tree::{
    ByPid, MuxHost, ORCHESTRATION_ENV, ancestry, by_pid_of, host_of, in_root, mux_host_of,
    workspace_owners,
};

/// In the order the view lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupKind {
    Stray,
    Gone,
    Workspace,
    Orchestration,
    Session,
    Server,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentNode {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub started_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcNode {
    pub pid: u32,
    pub comm: String,
    pub label: String,
    pub cpu_percent: f64,
    pub rss_kb: u64,
    pub elapsed_seconds: f64,
    /// Share of the GPUs, only where processes can be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_percent: Option<f64>,
    pub children: Vec<Self>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub name: String,
    pub kind: GroupKind,
    pub cpu_percent: f64,
    pub rss_kb: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_percent: Option<f64>,
    pub procs: usize,
    pub roots: Vec<ProcNode>,
    pub subagents: Vec<SubagentNode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub at: f64,
    #[serde(default)]
    pub groups: Vec<Group>,
    /// So the next sample can turn the difference into a CPU share.
    pub cpu_seconds: BTreeMap<String, f64>,
}

#[derive(Clone, Copy)]
pub struct Input<'a> {
    pub procs: &'a [ProcInfo],
    pub root: &'a str,
    pub server_pid: Option<u32>,
    /// Another server running this root's panes is a stray.
    pub live_host: Option<u32>,
    pub known: &'a HashSet<String>,
    pub subagents: &'a dyn Fn(&str) -> Vec<SubagentNode>,
    /// For CPU shares from the CPU seconds used since.
    pub previous: Option<&'a Snapshot>,
    /// GPU share by pid; none where it cannot be read.
    pub gpu: Option<&'a BTreeMap<u32, f64>>,
    pub now: f64,
}

impl std::fmt::Debug for Input<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("UsageInput")
            .field("root", &self.root)
            .field("procs", &self.procs.len())
            .finish_non_exhaustive()
    }
}

const LABEL_MAX: usize = 160;

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

// `/\S*\/node_modules\/\S*\/([^/\s]+)/g` replaced by its capture, within one whitespace-free word
fn collapse_node_modules(word: &str) -> String {
    const NM: &str = "/node_modules/";
    let mut out = String::new();
    let mut pos = 0;
    while let Some(tail) = word.get(pos..) {
        let found = (0..tail.len())
            .rev()
            .filter(|at| tail.get(*at..).is_some_and(|text| text.starts_with(NM)))
            .find_map(|at| {
                let rest = tail.get(at.saturating_add(NM.len())..)?;
                let end = rest
                    .char_indices()
                    .rev()
                    .find(|(end, ch)| {
                        *ch == '/'
                            && rest
                                .get(end.saturating_add(1)..)
                                .is_some_and(|name| !name.is_empty() && !name.starts_with('/'))
                    })
                    .map(|(end, _)| end)?;
                let seg_start = end.saturating_add(1);
                let seg = rest.get(seg_start..)?;
                let seg_len = seg.find('/').unwrap_or(seg.len());
                let seg_end = at
                    .saturating_add(NM.len())
                    .saturating_add(seg_start)
                    .saturating_add(seg_len);
                Some((seg_end, seg.get(..seg_len)?))
            });
        if let Some((end, capture)) = found {
            out.push_str(capture);
            pos = pos.saturating_add(end);
        } else {
            out.push_str(tail);
            break;
        }
    }
    out
}

/// A long executable path becomes its name.
///
/// Control characters are dropped, since a terminal would run them.
#[must_use]
pub fn short_label(command: &str) -> String {
    let is_control = |ch: char| matches!(u32::from(ch), 0..=0x1f | 0x7f..=0x9f);
    let clean: std::borrow::Cow<'_, str> = if command.chars().any(is_control) {
        command
            .chars()
            .filter(|ch| !is_control(*ch))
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
    let mut units = 0_usize;
    for ch in text.chars() {
        units = units.saturating_add(ch.len_utf16());
        if units > LABEL_MAX - 1 {
            break;
        }
        kept.push(ch);
    }
    kept.push('…');
    kept
}

/// A process not in `previous`, or a first sample, keeps the share `ps` reported.
#[must_use]
pub fn cpu_shares(procs: &[ProcInfo], previous: Option<&Snapshot>, now: f64) -> HashMap<u32, f64> {
    let wall = previous.map_or(0.0, |proc| (now - proc.at) / 1000.0);
    procs
        .iter()
        .map(|proc| {
            let before = previous
                .and_then(|text| text.cpu_seconds.get(&proc.pid.to_string()))
                .copied();
            let share = match before {
                Some(baseline) if wall > 0.0 && proc.cpu_seconds >= baseline => {
                    ((proc.cpu_seconds - baseline) / wall) * 100.0
                }
                _ => proc.cpu_percent,
            };
            (proc.pid, share)
        })
        .collect()
}

struct GroupContext<'a> {
    owners: &'a HashMap<u32, String>,
    root_hosts: &'a HashSet<u32>,
    input: &'a Input<'a>,
}

fn group_of(
    proc: &ProcInfo,
    chain: &[&ProcInfo],
    ctx: &GroupContext<'_>,
) -> Option<(String, GroupKind)> {
    let host_at = chain
        .iter()
        .position(|ancestor| mux_host_of(ancestor).is_some());
    let host: Option<MuxHost> = host_at
        .and_then(|index| chain.get(index))
        .and_then(|ancestor| mux_host_of(ancestor));
    let below = chain.get(..host_at.unwrap_or(chain.len())).unwrap_or(&[]);
    let ours = (host_at == Some(0) && ctx.root_hosts.contains(&proc.pid))
        || below.iter().any(|left| in_root(left, ctx.input.root));

    if let (Some(host), Some(live)) = (&host, ctx.input.live_host)
        && host.pid != live
        && ours
    {
        return Some((
            format!(
                "stray tmux {} ({})",
                host.session.as_deref().unwrap_or("?"),
                host.pid
            ),
            GroupKind::Stray,
        ));
    }

    if let Some(ws) = ctx.owners.get(&proc.pid)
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
        .filter_map(|left| left.env.get(ORCHESTRATION_ENV))
        .find(|text| text.starts_with('@'));
    if let Some(tab) = tab
        && ours
    {
        return Some((tab.clone(), GroupKind::Orchestration));
    }

    if let Some(server) = ctx.input.server_pid
        && chain.iter().any(|left| left.pid == server)
    {
        return Some(("server".to_owned(), GroupKind::Server));
    }

    if ours && host.is_some_and(|host| Some(host.pid) == ctx.input.live_host) {
        return Some(("session tmux".to_owned(), GroupKind::Session));
    }

    None
}

fn node_of(
    proc: &ProcInfo,
    members: &HashSet<u32>,
    kids: &HashMap<u32, Vec<&ProcInfo>>,
    shares: &HashMap<u32, f64>,
    gpu: Option<&BTreeMap<u32, f64>>,
) -> ProcNode {
    ProcNode {
        pid: proc.pid,
        comm: proc.comm.clone(),
        label: short_label(&proc.command),
        cpu_percent: shares.get(&proc.pid).copied().unwrap_or(0.0),
        rss_kb: proc.rss_kb,
        elapsed_seconds: proc.elapsed_seconds,
        gpu_percent: gpu.map(|shares| shares.get(&proc.pid).copied().unwrap_or(0.0)),
        children: kids.get(&proc.pid).map_or_default(|list| {
            list.iter()
                .filter(|ch| members.contains(&ch.pid))
                .map(|ch| node_of(ch, members, kids, shares, gpu))
                .collect()
        }),
    }
}

fn root_hosts(procs: &[ProcInfo], by_pid: &ByPid<'_>, root: &str) -> HashSet<u32> {
    procs
        .iter()
        .filter(|proc| in_root(proc, root))
        .filter_map(|proc| host_of(by_pid, proc.pid))
        .map(|host| host.pid)
        .collect()
}

/// Groups go by kind, then CPU; strays and gone workspaces come first, as they need action.
#[must_use]
pub fn snapshot(input: &Input<'_>) -> Snapshot {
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
    for proc in input.procs {
        if let Some((name, kind)) = group_of(proc, &ancestry(&by_pid, proc.pid), &ctx) {
            let key = (kind, name);
            placed.entry(key.clone()).or_insert_with(|| {
                order.push(key.clone());
                Vec::new()
            });
            if let Some(list) = placed.get_mut(&key) {
                list.push(proc);
            }
        }
    }

    let mut groups: Vec<Group> = order
        .into_iter()
        .filter_map(|key| {
            let procs = placed.remove(&key)?;
            let members: HashSet<u32> = procs.iter().map(|proc| proc.pid).collect();
            let mut kids: HashMap<u32, Vec<&ProcInfo>> = HashMap::new();
            for proc in &procs {
                kids.entry(proc.ppid).or_default().push(proc);
            }
            let (kind, name) = key;
            Some(Group {
                cpu_percent: procs.iter().fold(0.0, |text, proc| {
                    text + shares.get(&proc.pid).copied().unwrap_or(0.0)
                }),
                rss_kb: procs.iter().map(|proc| proc.rss_kb).sum(),
                gpu_percent: input.gpu.map(|shares| {
                    procs.iter().fold(0.0, |sum, proc| {
                        sum + shares.get(&proc.pid).copied().unwrap_or(0.0)
                    })
                }),
                procs: procs.len(),
                roots: procs
                    .iter()
                    .filter(|proc| !members.contains(&proc.ppid))
                    .map(|proc| node_of(proc, &members, &kids, &shares, input.gpu))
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

    groups.sort_by(|left, right| {
        left.kind
            .cmp(&right.kind)
            .then_with(|| {
                right
                    .cpu_percent
                    .partial_cmp(&left.cpu_percent)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| locale_cmp(&left.name, &right.name))
    });

    Snapshot {
        at: input.now,
        groups,
        cpu_seconds: input
            .procs
            .iter()
            .map(|proc| (proc.pid.to_string(), proc.cpu_seconds))
            .collect(),
    }
}
