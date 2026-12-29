//! Starting a workspace's agent on the server, which `tab`, `thaw` and the lifecycle commands share.

use ob_ws::LaunchRole;

use ob_fs::{Pace as _, SystemPace};
use ob_shellview::shell_quote;

use crate::Ctx;
use crate::failure::Failure;
use crate::session_agent::{self, Ensured};
use crate::up::headless;

pub(crate) fn log(ctx: &mut Ctx<'_>, text: &str) {
    drop(writeln!(ctx.err, "{text}"));
}

/// The command that opens `ws` later.
pub(crate) fn tab_command(ws: &str, prompt: Option<&str>) -> String {
    let mut command = format!("overbridge tab {}", shell_quote(ws));

    if let Some(text) = prompt.filter(|text| !text.is_empty()) {
        command.push_str(" --prompt ");
        command.push_str(&shell_quote(text));
    }

    command
}

/// The workspace to open, its agent's first message and whether it continues its conversation.
#[derive(Clone, Copy)]
pub(crate) struct Opening<'open> {
    pub(crate) ws: &'open str,
    pub(crate) prompt: Option<&'open str>,
    pub(crate) resume: bool,
    /// The role the agent starts with.
    pub(crate) role: LaunchRole,
}

/// Have obd run the agent of `ws`; the error is why it did not start.
pub(crate) fn open_tab(ctx: &mut Ctx<'_>, opening: &Opening<'_>) -> Result<(), String> {
    let Opening {
        ws,
        prompt,
        resume,
        role,
    } = *opening;
    let Some(api) = headless(ctx) else {
        log(
            ctx,
            &format!(
                "{ws}: the server is disabled, so no agent runs. Unset OVERBRIDGE_NO_SERVER and run `overbridge up`"
            ),
        );

        return Ok(());
    };
    let pause = |delay| SystemPace.pause(delay);

    match session_agent::ensure(api, &pause, ws, (prompt, resume, role)) {
        Ok(Ensured::Started) => log(ctx, &format!("{ws}: its agent runs on the server")),
        Ok(Ensured::Running) if prompt.is_some_and(|text| !text.is_empty()) => {
            log(
                ctx,
                &format!("{ws} already runs its agent. Prompt not sent"),
            );
        }
        Ok(Ensured::Running) => {}
        Err(why) => return Err(why),
    }

    Ok(())
}

/// `open_tab`, failing with the recovery command if the agent did not start.
pub(crate) fn require_tab(ctx: &mut Ctx<'_>, opening: &Opening<'_>) -> Result<(), Failure> {
    let (ws, prompt) = (opening.ws, opening.prompt);

    open_tab(ctx, opening).map_err(|why| {
        Failure::say(format!(
            "{ws} exists but its agent did not start ({why}). Open it with: {}",
            tab_command(ws, prompt)
        ))
    })
}
