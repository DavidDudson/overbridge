//! The launch of `ws`'s agent as the JSON the GUI's terminal runs (`GET /ws/<ws>/spawn/agent`, schema `gui-spawn`).
//!
//! The spec is `first_launch_in`'s `spawn_spec`, whose goldens were recorded from the TypeScript `agentSpawnSpec`.
//! The orchestration tabs that run a program rather than a workspace's agent have a spec too: `@root` is the orchestrator's Claude and
//! `@explore` is `overbridge explore`, both started in the root.

use serde_json::{Value, json};

use crate::failure::Failure;
use crate::invocation::{Vars, first_launch_in};
use crate::locked::locked;
use crate::orchestration::first_launch_of;
use crate::site::{Site, on_path};

const ROOT_TAB: &str = "@root";
const EXPLORE_TAB: &str = "@explore";

/// Whether `name` is an orchestration tab this serves a spec for.
#[must_use]
pub fn is_orchestration_session(name: &str) -> bool {
    matches!(name, ROOT_TAB | EXPLORE_TAB)
}

fn orchestration_spec(site: &mut Site<'_>, tab: &str, inherited: &Vars) -> Result<Value, Failure> {
    let root = site.env.root.clone();

    if tab == EXPLORE_TAB {
        return Ok(json!({ "argv": ["overbridge", "explore"], "env": {}, "cwd": root }));
    }
    let launch = first_launch_of(site, tab, inherited)?;

    let argv = guarded(site.var, tab, launch.argv);

    Ok(json!({ "argv": argv, "env": launch.env, "cwd": root }))
}

/// `cmd` behind the agent lock. The caller may be `obd`, so the `ob` that takes the lock is looked up; with none installed
/// the agent has no tool server either, which the launch already warns about.
fn guarded(var: &dyn Fn(&str) -> Option<String>, ws: &str, cmd: Vec<String>) -> Vec<String> {
    let ob = var("OVERBRIDGE_OB")
        .filter(|text| !text.is_empty())
        .or_else(|| on_path("ob", var).map(|path| path.display().to_string()));

    match ob {
        Some(ob) => locked(&[ob], ws, &cmd),
        None => cmd,
    }
}

/// The spec of `ws`'s agent, or of the orchestration tab it names, over the env the agent will start in.
///
/// # Errors
/// The workspace or the root config cannot be read, a file cannot be written, or a repo's config or dev shell fails.
pub fn spawn_spec(site: &mut Site<'_>, ws: &str, process_env: &Vars) -> Result<Value, Failure> {
    if is_orchestration_session(ws) {
        return orchestration_spec(site, ws, process_env);
    }

    let mut launch = first_launch_in(site, ws, &[], process_env)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    launch.cmd = guarded(site.var, ws, launch.cmd);

    Ok(launch.spawn_spec())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_spec_starts_the_agent_behind_the_lock() {
        let var = |name: &str| (name == "OVERBRIDGE_OB").then(|| "/opt/ob".to_owned());

        assert_eq!(
            guarded(&var, "w", vec!["claude".to_owned()]),
            ["/opt/ob", "agent-exec", "w", "--", "claude"]
        );
    }
}
