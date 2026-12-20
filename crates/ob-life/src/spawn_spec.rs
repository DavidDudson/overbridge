//! `agent-spawn-spec <ws>`: the launch of `ws`'s agent as the JSON the GUI's terminal runs (`GET /ws/<ws>/spawn/agent`, schema `gui-spawn`).
//!
//! The spec is `first_launch`'s `spawn_spec`, whose goldens were recorded from the TypeScript `agentSpawnSpec`; this only prints it.
//! The orchestration tabs that run a program rather than a workspace's agent have a spec too: `@root` is the orchestrator's Claude and
//! `@explore` is `overbridge explore`, both started in the root.

use serde_json::{Value, json};

use crate::Ctx;
use crate::agent_invocation::first_launch_in;
use crate::claude::{orchestration_launch_in, process_env};
use crate::failure::Failure;

const ROOT_TAB: &str = "@root";
const EXPLORE_TAB: &str = "@explore";

/// Whether `name` is an orchestration tab this serves a spec for.
fn is_orchestration_session(name: &str) -> bool {
    matches!(name, ROOT_TAB | EXPLORE_TAB)
}

fn orchestration_spec(ctx: &mut Ctx<'_>, tab: &str) -> Result<Value, Failure> {
    let root = ctx.env.root.clone();

    if tab == EXPLORE_TAB {
        return Ok(json!({ "argv": ["overbridge", "explore"], "env": {}, "cwd": root }));
    }
    let launch = orchestration_launch_in(ctx, tab, &process_env())?;

    Ok(json!({ "argv": launch.argv, "env": launch.env, "cwd": root }))
}

pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let [ws] = words else {
        return Err(Failure::say("usage: overbridge agent-spawn-spec <name>"));
    };
    let spec = if is_orchestration_session(ws) {
        orchestration_spec(ctx, ws)?
    } else {
        first_launch_in(ctx, ws, &[], &process_env())
            .map_err(|fault| Failure::say(fault.to_string()))?
            .spawn_spec()
    };

    writeln!(ctx.out, "{spec}").map_err(|fault| Failure::say(fault.to_string()))
}
