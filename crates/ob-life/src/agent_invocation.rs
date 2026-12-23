//! What starts a workspace's agent: its argv, folder and env (`agentInvocation`, `firstLaunch` and `agentSpawnSpec` of `src/commands.ts`).
//! The builder is `ob-launch`, which `obd` also runs; its tests replay `tests/golden/agent-invocation.json`, recorded from the TypeScript `agentInvocation` before the TypeScript supervisor was deleted.

pub use ob_launch::{AgentInvocation, InvocationError, Vars};

use ob_cli::Env;
use ob_ws::LaunchRole;

use crate::Io;
use crate::failure::Failure;
use crate::{Ctx, ctx_of};

/// What starts `ws`'s agent with `extra` after its launch layers' arguments (`agentInvocation`).
///
/// `process_env` is the env the agent will be started over, which the dev shell's env and the git hooks are worked out from.
///
/// # Errors
/// The workspace or the root config cannot be read, a file cannot be written, or a repo's config or dev shell fails.
pub fn agent_invocation(
    env: &Env,
    io: &mut Io<'_>,
    ws: &str,
    extra: &[String],
    process_env: &Vars,
) -> Result<AgentInvocation, InvocationError> {
    ob_launch::invoke(
        &mut ctx_of(env, io).site(),
        ws,
        LaunchRole::Implementer,
        extra,
        process_env,
    )
    .map_err(InvocationError::of)
}

/// The agent's first launch (`firstLaunch`): `--continue` stays only when the agent has a conversation to resume.
///
/// # Errors
/// As [`agent_invocation`].
pub fn first_launch(
    env: &Env,
    io: &mut Io<'_>,
    ws: &str,
    extra: &[String],
    process_env: &Vars,
) -> Result<AgentInvocation, InvocationError> {
    first_launch_in(&mut ctx_of(env, io), ws, extra, process_env)
}

/// [`first_launch`] over a command's context.
pub(crate) fn first_launch_in(
    ctx: &mut Ctx<'_>,
    ws: &str,
    extra: &[String],
    process_env: &Vars,
) -> Result<AgentInvocation, InvocationError> {
    ob_launch::first_launch_in(&mut ctx.site(), ws, extra, process_env)
}

/// `ob-launch`'s `invoke` over a command's context.
pub(crate) fn invoke(
    ctx: &mut Ctx<'_>,
    ws: &str,
    role: LaunchRole,
    extra: &[String],
    process_env: &Vars,
) -> Result<AgentInvocation, Failure> {
    let mut launch = ob_launch::invoke(&mut ctx.site(), ws, role, extra, process_env)?;
    launch.cmd = ob_launch::locked(&ob_launch::own_command(ctx.var), ws, &launch.cmd);

    Ok(launch)
}
