//! The panes a tmux server from a build before the tmux removal still runs.

use std::collections::{HashMap, HashSet};

use crate::model::ProcInfo;
use crate::parse::basename;
use crate::tree::{WORKSPACE_ENV, exe_name};

/// A process to stop. The command tells it apart from a later process with the same pid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stale {
    pub pid: u32,
    pub command: String,
}

/// A pane left alone because an agent runs in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptAgent {
    pub pid: u32,
    pub ws: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OldPanes {
    pub stop: Vec<Stale>,
    pub agents: Vec<KeptAgent>,
}

type Children<'a> = HashMap<u32, Vec<&'a ProcInfo>>;

/// The words after `ob`, `overbridge` or `bun cli.ts`; `None` for any other program.
fn ob_args(command: &str) -> Option<impl Iterator<Item = &str>> {
    let mut words = command
        .split_whitespace()
        .map(|word| word.trim_matches(['\'', '"']));
    let program = basename(words.next()?);
    let ours = matches!(
        program,
        "ob" | "overbridge" | ".ob-wrapped" | ".overbridge-wrapped"
    ) || (program == "bun" && words.next()?.ends_with("cli.ts"));
    ours.then_some(words)
}

/// Whether `command` runs overbridge, its daemon or a holder.
#[must_use]
pub fn is_ob(command: &str) -> bool {
    command.split_whitespace().next().is_some_and(|program| {
        matches!(
            basename(program.trim_matches(['\'', '"'])),
            "ob" | "overbridge" | "obd" | ".ob-wrapped" | ".overbridge-wrapped" | ".obd-wrapped"
        )
    })
}

/// The commands the old build ran as panes. A terminal pane ran `ob shell`, which holds the user's own programs.
fn is_view(command: &str) -> bool {
    let words: Vec<&str> = ob_args(command).into_iter().flatten().collect();
    match words.as_slice() {
        ["sidebar" | "turns" | "local-review-pane", ..]
        | [
            "explore" | "perf" | "prs" | "requests" | "reviews" | "top" | "worklist" | "propose-ui",
        ]
        | ["diff", "pane" | "viewer", ..]
        | ["explore", "panel", ..]
        | ["artifacts", "viewer", ..] => true,
        ["top", flag, ..] => flag.starts_with("--ws"),
        ["propose-ui", word, ..] => *word != "decide",
        _ => false,
    }
}

/// `--settings` marks a launched agent: a pane may also run `claude auth status`.
fn is_agent(proc: &ProcInfo) -> bool {
    agent_args(proc).is_some()
        || (matches!(exe_name(&proc.command), "claude" | ".claude-wrapped")
            && proc.command.contains(" --settings "))
}

/// The words after `ob claude`.
fn agent_args(proc: &ProcInfo) -> Option<impl Iterator<Item = &str>> {
    let mut args = ob_args(&proc.command)?;
    (args.next() == Some("claude")).then_some(args)
}

/// The launcher's own argument, else the name the pane set.
fn workspace_of(tree: &[&ProcInfo]) -> Option<String> {
    let named = |proc: &&ProcInfo| {
        agent_args(proc)?
            .next()
            .filter(|word| !word.starts_with('-'))
            .map(str::to_owned)
    };
    let set = |proc: &&ProcInfo| {
        proc.env
            .get(WORKSPACE_ENV)
            .filter(|name| !name.is_empty())
            .cloned()
    };
    tree.iter()
        .find_map(named)
        .or_else(|| tree.iter().find_map(set))
}

fn started_with(proc: &ProcInfo, flag: &str) -> bool {
    exe_name(&proc.command) == "tmux"
        && proc
            .command
            .split_once(flag)
            .is_some_and(|(_, rest)| rest.is_empty() || rest.starts_with(' '))
}

/// The daemon and the agent holders outlive any pane that happened to start them.
fn is_daemon(proc: &ProcInfo) -> bool {
    matches!(exe_name(&proc.command), "obd" | ".obd-wrapped")
}

/// A shell that `tmux` started for the pane's command line.
fn is_wrapper(proc: &ProcInfo) -> bool {
    let mut words = proc.command.split_whitespace();
    words.next().is_some_and(|program| program.ends_with("sh")) && words.next() == Some("-c")
}

fn members<'a>(pane: &'a ProcInfo, children: &Children<'a>) -> Vec<&'a ProcInfo> {
    let mut seen = HashSet::new();
    let mut queue = vec![pane];
    let mut out = Vec::new();
    while let Some(proc) = queue.pop() {
        if is_daemon(proc) || !seen.insert(proc.pid) {
            continue;
        }
        out.push(proc);
        queue.extend(children.get(&proc.pid).into_iter().flatten());
    }
    out
}

fn runs_view(pane: &ProcInfo, children: &Children<'_>) -> bool {
    is_view(&pane.command)
        || (is_wrapper(pane)
            && children
                .get(&pane.pid)
                .into_iter()
                .flatten()
                .any(|child| is_view(&child.command)))
}

/// The panes of every tmux server started with `conf`: overbridge's views are stopped, those with an agent are kept, and any
/// other pane is the user's.
#[must_use]
pub fn old_panes(procs: &[ProcInfo], conf: &str) -> OldPanes {
    let flag = format!(" -f {conf}");
    let children = procs.iter().fold(Children::new(), |mut map, proc| {
        map.entry(proc.ppid).or_default().push(proc);
        map
    });
    procs
        .iter()
        .filter(|proc| started_with(proc, &flag))
        .flat_map(|server| children.get(&server.pid).into_iter().flatten())
        .fold(OldPanes::default(), |mut out, pane| {
            let tree = members(pane, &children);
            if let Some(agent) = tree.iter().find(|proc| is_agent(proc)) {
                out.agents.push(KeptAgent {
                    pid: agent.pid,
                    ws: workspace_of(&tree),
                });
            } else if runs_view(pane, &children) {
                out.stop.extend(tree.iter().map(|proc| Stale {
                    pid: proc.pid,
                    command: proc.command.clone(),
                }));
            }
            out
        })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const CONF: &str = "/r/.overbridge/tmux.conf";
    const SERVER: &str = "tmux -f /r/.overbridge/tmux.conf start-server ; attach-session -t =w";

    fn proc(id: u32, parent: u32, command: &str) -> ProcInfo {
        ProcInfo {
            pid: id,
            ppid: parent,
            comm: String::new(),
            command: command.to_owned(),
            cpu_percent: 0.0,
            cpu_seconds: 0.0,
            rss_kb: 0,
            elapsed_seconds: 0.0,
            env: std::collections::BTreeMap::new(),
            cwd: None,
            proc_state: None,
        }
    }

    fn stopped(procs: &[ProcInfo]) -> Vec<u32> {
        let mut pids: Vec<u32> = old_panes(procs, CONF)
            .stop
            .iter()
            .map(|stale| stale.pid)
            .collect();
        pids.sort_unstable();
        pids
    }

    #[rstest]
    #[case::sidebar("/nix/store/x/bin/ob sidebar --ws w1")]
    #[case::wrapped(".ob-wrapped top --ws w1")]
    #[case::turns("overbridge turns --ws w1")]
    #[case::diff("ob diff pane w1")]
    #[case::bun("bun /x/src/cli.ts sidebar")]
    fn a_view_pane_is_stopped_with_its_children(#[case] pane: &str) {
        let procs = [
            proc(1, 0, "systemd"),
            proc(10, 1, SERVER),
            proc(11, 10, pane),
            proc(12, 11, "git status"),
        ];

        assert_eq!(stopped(&procs), [11, 12]);
    }

    #[test]
    fn a_shell_that_wraps_the_pane_command_goes_with_it() {
        let procs = [
            proc(10, 1, SERVER),
            proc(11, 10, "/bin/zsh -c '/x/ob' 'sidebar'"),
            proc(12, 11, "/x/ob sidebar"),
        ];

        assert_eq!(stopped(&procs), [11, 12]);
    }

    #[rstest]
    #[case::the_users_shell(SERVER, "-zsh", "ob sidebar")]
    #[case::a_terminal_pane(SERVER, "ob shell r --ws w1 -- /bin/zsh", "nvim notes.md")]
    #[case::an_explore_shell(SERVER, "ob explore shell r", "git log")]
    #[case::another_program(SERVER, "nvim", "git status")]
    #[case::another_server("tmux new-session", "ob sidebar", "git status")]
    #[case::another_root("tmux -f /other/.overbridge/tmux.conf", "ob sidebar", "git status")]
    #[case::a_longer_path("tmux -f /r/.overbridge/tmux.conf.bak", "ob sidebar", "git status")]
    #[case::not_tmux("vim -f /r/.overbridge/tmux.conf", "ob sidebar", "git status")]
    fn anything_else_is_left_alone(#[case] server: &str, #[case] pane: &str, #[case] child: &str) {
        let procs = [proc(10, 1, server), proc(11, 10, pane), proc(12, 11, child)];

        assert_eq!(old_panes(&procs, CONF), OldPanes::default());
    }

    #[rstest]
    #[case::launcher("ob claude w1 -- --continue", "git status")]
    #[case::replaced("claude --settings s.json", "node tool.js")]
    #[case::under_the_launcher("ob keep w1", ".claude-wrapped --settings s.json")]
    fn a_pane_with_an_agent_is_kept(#[case] pane: &str, #[case] child: &str) {
        let procs = [proc(10, 1, SERVER), proc(11, 10, pane), proc(12, 11, child)];
        let found = old_panes(&procs, CONF);

        assert_eq!((found.stop.len(), found.agents.len()), (0, 1));
    }

    #[test]
    fn a_kept_agent_is_named_by_its_workspace() {
        let procs = [
            proc(10, 1, SERVER),
            proc(11, 10, "ob claude w1 -- --continue"),
        ];

        assert_eq!(
            old_panes(&procs, CONF).agents,
            [KeptAgent {
                pid: 11,
                ws: Some("w1".to_owned())
            }]
        );
    }

    #[test]
    fn a_login_probe_is_no_agent_and_a_daemon_survives_its_pane() {
        let procs = [
            proc(10, 1, SERVER),
            proc(11, 10, "ob sidebar"),
            proc(12, 11, "claude auth status --json"),
            proc(13, 11, "/x/obd serve"),
            proc(14, 13, "/x/obd hold"),
        ];

        assert_eq!(stopped(&procs), [11, 12]);
    }
}
