//! A workspace agent's argv, folder and env. The builder is `ob-launch`, which `obd` also runs; its tests replay
//! `tests/golden/agent-invocation.json`.

pub use ob_launch::{AgentInvocation, InvocationError, Vars};

use ob_cli::Env;
use ob_ws::LaunchRole;

use crate::Io;
use crate::failure::Failure;
use crate::{Ctx, ctx_of};

/// `ws`'s agent start with `extra` after its launch layers' arguments. The dev shell env and git hooks are worked out from `process_env`, the env
/// the agent starts over.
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

/// The first launch: `--continue` stays only with a conversation to resume.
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
