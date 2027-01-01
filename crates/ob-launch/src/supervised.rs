//! The argv of a supervised agent, split where its supervisor changes it.

use std::path::PathBuf;

use ob_ws::LaunchRole;

use crate::Failure;
use crate::invocation::{Vars, invoke};
use crate::locked::locked;
use crate::orchestration::launch_of;
use crate::site::{Site, own_command};

/// Marks where the supervisor changes the argv, to find it again in an invocation built around it.
pub const EXTRA_MARKER: &str = "__overbridge_extra_marker__";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supervised {
    pub head: Vec<String>,
    pub tail: Vec<String>,
    /// Added over the env the agent already has.
    pub env: Vars,
}

/// The first start of a workspace's agent under a supervisor: `head + tail` is its argv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupervisedStart {
    pub head: Vec<String>,
    pub tail: Vec<String>,
    pub cwd: PathBuf,
    /// The whole env the invocation adds.
    pub env: Vars,
    /// The env names the launch settings set.
    pub launch_env: Vec<String>,
}

/// Starts as the tmux pane does, behind the agent's lock.
///
/// # Errors
/// As [`invoke`], or a wrapper hid the agent's arguments.
pub fn supervised_start(
    site: &mut Site<'_>,
    (ws, role): (&str, LaunchRole),
    process_env: &Vars,
) -> Result<SupervisedStart, Failure> {
    let extra = [EXTRA_MARKER.to_owned()];
    let built = invoke(site, ws, role, &extra, process_env)?;
    let argv = locked(&own_command(site.var), ws, &built.cmd);
    let (head, tail) = split_marker(&argv)
        .ok_or_else(|| Failure::say("the launch command hides the agent's arguments".to_owned()))?;

    Ok(SupervisedStart {
        head,
        tail,
        cwd: built.cwd,
        env: built.env,
        launch_env: built.launch_env,
    })
}

/// None when a wrapper hid the marker.
#[must_use]
pub fn split_marker(argv: &[String]) -> Option<(Vec<String>, Vec<String>)> {
    let at = argv.iter().position(|item| item == EXTRA_MARKER)?;

    Some((
        argv.get(..at)?.to_vec(),
        argv.get(at.saturating_add(1)..)?.to_vec(),
    ))
}

/// Uses the settings as they are now, for the role the agent started in.
///
/// # Errors
/// As [`invoke`], or a wrapper hid the agent's arguments.
pub fn supervised(
    site: &mut Site<'_>,
    (ws, role): (&str, LaunchRole),
    process_env: &Vars,
) -> Result<Supervised, Failure> {
    if ws == "@root" {
        return orchestrator(site, ws, process_env);
    }
    let start = supervised_start(site, (ws, role), process_env)?;
    let env = start
        .env
        .into_iter()
        .filter(|(name, _)| start.launch_env.contains(name))
        .collect();

    Ok(Supervised {
        head: start.head,
        tail: start.tail,
        env,
    })
}

fn orchestrator(site: &mut Site<'_>, tab: &str, process_env: &Vars) -> Result<Supervised, Failure> {
    let launch = launch_of(site, tab, vec![EXTRA_MARKER.to_owned()], process_env)?;
    let argv = locked(&own_command(site.var), tab, &launch.argv);
    let (head, tail) = split_marker(&argv)
        .ok_or_else(|| Failure::say("the launch command hides the agent's arguments".to_owned()))?;

    Ok(Supervised {
        head,
        tail,
        env: launch.env,
    })
}
