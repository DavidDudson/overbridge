//! Who runs the command: the workspace whose supervisor is above this process, else `$OVERBRIDGE_NAME`, and whether it is an agent.

use std::io::IsTerminal as _;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

use ob_pty::supervise::read_launcher;

use crate::Ctx;
use crate::failure::Failure;
use crate::layout::is_tab;
use crate::order::{PS_LIMIT, pid_alive};
use crate::state::read_state_value;

const MAX_ANCESTORS: usize = 64;

/// The caller of a command.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Caller {
    pub(crate) ws: Option<String>,
    pub(crate) agent: bool,
    /// Whether an orchestration tab's own agent is calling: it has no workspace, so `ws` cannot say so.
    pub(crate) tab: bool,
    /// Whether stdin is a terminal: an agent's shell has none, and unsetting variables cannot give it one.
    pub(crate) interactive: bool,
}

impl Caller {
    /// Whether the caller is an orchestration tab, which may act on any workspace.
    pub(crate) fn is_orchestrator(&self) -> bool {
        self.tab || self.ws.as_deref().is_some_and(is_tab)
    }
}

/// The parent of `pid`: from `/proc` where there is one, else from one bounded `ps`; none when it has none.
fn parent_of(pid: u32) -> Option<u32> {
    if !Path::new("/proc/self").exists() {
        let asked = ob_spawn::capture(
            Command::new("ps").args(["-o", "ppid=", "-p", &pid.to_string()]),
            PS_LIMIT,
        )
        .ok()?;

        return asked.success.then(|| asked.stdout.parse().ok())?;
    }
    let text =
        std::fs::read_to_string(Path::new("/proc").join(pid.to_string()).join("stat")).ok()?;
    let (_, rest) = text.rsplit_once(')')?;

    rest.split_whitespace().nth(1)?.parse().ok()
}

/// `pid` and its ancestors, nearest first, stopping at pid 1, a loop, or after 64 steps.
fn ancestry(pid: u32) -> Vec<u32> {
    let mut chain = Vec::new();
    let mut at = Some(pid);

    while let Some(each) = at {
        if each <= 1 || chain.contains(&each) || chain.len() >= MAX_ANCESTORS {
            break;
        }
        chain.push(each);
        at = parent_of(each);
    }

    chain
}

/// Who is calling.
pub(crate) fn current_caller(ctx: &Ctx<'_>) -> Result<Caller, Failure> {
    let state = read_state_value(ctx)?;
    let names: Vec<String> = state
        .as_ref()
        .and_then(|root| root.get("workspaces"))
        .and_then(Value::as_object)
        .map_or_default(|all| all.keys().cloned().collect());
    let meta = ctx.env.meta();
    let chain = ancestry(std::process::id());
    let above = names.into_iter().find(|name| {
        read_launcher(&meta, name).is_some_and(|launcher| {
            pid_alive(launcher.pid.into())
                && pid_alive(launcher.child.into())
                && chain.contains(&launcher.pid)
        })
    });
    let from_env = (ctx.var)("OVERBRIDGE_NAME").filter(|name| !name.is_empty());
    let agent = above.is_some() || (ctx.var)("CLAUDECODE").as_deref() == Some("1");

    let ws = above.or(from_env);
    // a workspace's launcher or name outranks the tab variable, so its agent cannot claim to be a tab
    let tab = ws.is_none() && (ctx.var)("OVERBRIDGE_TAB").is_some_and(|tab| is_tab(&tab));

    Ok(Caller {
        ws,
        agent,
        tab,
        interactive: std::io::stdin().is_terminal(),
    })
}
