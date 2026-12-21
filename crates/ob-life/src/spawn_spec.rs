//! `agent-spawn-spec <ws>`: the launch of `ws`'s agent as the JSON the GUI's terminal runs (`GET /ws/<ws>/spawn/agent`, schema `gui-spawn`).
//!
//! The spec is `ob-launch`'s `spawn_spec`, which `obd` builds in its own process; this prints it.

use crate::Ctx;
use crate::claude::process_env;
use crate::failure::Failure;

pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let [ws] = words else {
        return Err(Failure::say("usage: overbridge agent-spawn-spec <name>"));
    };
    let spec = ob_launch::spawn_spec(&mut ctx.site(), ws, &process_env())?;

    writeln!(ctx.out, "{spec}").map_err(|fault| Failure::say(fault.to_string()))
}
