//! `agent-spawn-spec <ws>`: the launch of `ws`'s agent as the JSON the GUI's terminal runs (`GET /ws/<ws>/spawn/agent`, schema `gui-spawn`).
//!
//! The spec is `first_launch`'s `spawn_spec`, whose goldens were recorded from the TypeScript `agentSpawnSpec`; this only prints it.

use crate::Ctx;
use crate::agent_invocation::first_launch_in;
use crate::claude::process_env;
use crate::failure::Failure;

pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let [ws] = words else {
        return Err(Failure::say("usage: overbridge agent-spawn-spec <name>"));
    };
    let launch = first_launch_in(ctx, ws, &[], &process_env())
        .map_err(|fault| Failure::say(fault.to_string()))?;

    writeln!(ctx.out, "{}", launch.spawn_spec()).map_err(|fault| Failure::say(fault.to_string()))
}
