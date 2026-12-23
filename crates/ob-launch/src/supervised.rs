//! The argv of a supervised agent, split where its supervisor changes it.

use ob_ws::{CODE_MODE_ENV, LaunchRole};

use crate::Failure;
use crate::invocation::{Vars, invoke, launch_of_workspace};
use crate::locked::locked;
use crate::site::{Site, own_command};
use crate::state::{agent_of, read_workspace};

/// Stands where the supervisor changes the argv, to find it again in an invocation built around it.
pub const EXTRA_MARKER: &str = "__overbridge_extra_marker__";

/// What a supervised start takes from the launch settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supervised {
    pub head: Vec<String>,
    pub tail: Vec<String>,
    /// The env the launch settings set, to add over the env the agent already has.
    pub env: Vars,
}

/// What comes before and after [`EXTRA_MARKER`] in an argv; none when a wrapper hid it.
#[must_use]
pub fn split_marker(argv: &[String]) -> Option<(Vec<String>, Vec<String>)> {
    let at = argv.iter().position(|item| item == EXTRA_MARKER)?;

    Some((
        argv.get(..at)?.to_vec(),
        argv.get(at.saturating_add(1)..)?.to_vec(),
    ))
}

/// `ws`'s supervised start as its settings are now, for an implementer.
///
/// # Errors
/// As [`invoke`], or a wrapper hid the agent's arguments.
pub fn supervised(
    site: &mut Site<'_>,
    ws: &str,
    process_env: &Vars,
) -> Result<Supervised, Failure> {
    let role = LaunchRole::Implementer;
    let extra = [EXTRA_MARKER.to_owned()];
    let built = invoke(site, ws, role, &extra, process_env)?;
    let argv = locked(&own_command(site.var), ws, &built.cmd);
    let (head, tail) = split_marker(&argv)
        .ok_or_else(|| Failure::say("the launch command hides the agent's arguments".to_owned()))?;
    let record = read_workspace(site.env, ws)?;
    let launch = launch_of_workspace(site, &record, &agent_of(&record)?, role)?;
    let mut env = Vars::new();

    if let Some(mode) = built.env.get(CODE_MODE_ENV) {
        env.insert(CODE_MODE_ENV.to_owned(), mode.clone());
    }
    env.extend(launch.env);

    Ok(Supervised { head, tail, env })
}
