//! `agent-spawn-spec <ws>`: prints `ob-launch`'s `spawn_spec`, the agent launch JSON the GUI terminal runs (`GET /ws/<ws>/spawn/agent`, schema
//! `gui-spawn`); `obd` builds it in its own process.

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
