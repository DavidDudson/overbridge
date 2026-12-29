//! `send <workspace> <text>`: put a message in a workspace's inbox, which its agent's hooks deliver.

use ob_fs::SystemPace;
use ob_fs::inbox::Notice;
use ob_inbox::{push, push_fresh};
use ob_proc::tree::runs_agent;

use crate::Ctx;
use crate::failure::Failure;
use crate::state::read_workspace;

const USAGE: &str = "usage: overbridge send <workspace> <text>";

/// Tell `workspace`'s agent something overbridge has for it, in its inbox.
pub(crate) fn tell(
    ctx: &Ctx<'_>,
    workspace: &str,
    notice: Notice,
    text: &str,
) -> Result<(), Failure> {
    if push(&ctx.env.meta(), workspace, notice, text, &SystemPace) {
        return Ok(());
    }

    Err(Failure::say(format!("could not write {workspace}'s inbox")))
}

/// [`tell`] for a task that should start a new conversation in an iceboxed workspace.
pub(crate) fn tell_fresh(
    ctx: &Ctx<'_>,
    workspace: &str,
    notice: Notice,
    text: &str,
) -> Result<(), Failure> {
    if push_fresh(&ctx.env.meta(), workspace, notice, text, &SystemPace) {
        return Ok(());
    }

    Err(Failure::say(format!("could not write {workspace}'s inbox")))
}

/// `overbridge send`. A state file it cannot read is reported as a message.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    deliver(ctx, words).map_err(|failure| match failure {
        Failure::Fallback => Failure::say(
            "send: state.json holds a workspace record of a shape this command does not read",
        ),
        Failure::Message(text) => Failure::Message(text),
        Failure::Reported => Failure::Reported,
    })
}

fn deliver(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let Some((name, rest)) = words.split_first() else {
        return Err(Failure::say(USAGE));
    };
    let text = rest.strip_prefix(&["--"]).unwrap_or(rest).join(" ");
    let message = text.trim();

    if name.is_empty() || text.is_empty() {
        return Err(Failure::say(USAGE));
    }
    let iceboxed = !runs_agent(name) && read_workspace(ctx, name)?.contains_key("iceboxed");

    if message.is_empty() {
        return Err(Failure::say(format!("{USAGE}: the message is empty")));
    }

    if iceboxed {
        return Err(Failure::say(format!(
            "{name} is iceboxed, so no agent is running. Thaw it first with `overbridge thaw {name}`"
        )));
    }
    tell(ctx, name, Notice::Message(ob_inbox::caller()), message)?;
    drop(writeln!(ctx.out, "sent to {name}'s inbox"));

    Ok(())
}
