//! `overbridge rm <name> --begin [--cause <cause>]`: refuse at once when git holds unsaved work, mark the workspace removing and start the
//! detached worker. It never moves tabs: where the user lands is the calling frontend's own focus, so a daemon that runs this has no
//! tab to leave.

use crate::args::parse;
use crate::failure::Failure;
use crate::layout::own_command;
use crate::rm_begin::{Begin, BeginIo, Landing, begin_removal, worker_spawner};
use crate::{Ctx, Session};

const USAGE: &str = "usage: overbridge rm <name> --begin [--cause cleanup|kill|watching]";

/// The causes a frontend may credit a removal to.
const CAUSES: [&str; 3] = ["cleanup", "kill", "watching"];

/// `overbridge rm <name> --begin`.
pub(crate) fn run(ctx: &mut Ctx<'_>, session: &dyn Session, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["cause"], &["begin"])?;
    let [name] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    let cause = parsed.value("cause");

    if cause.is_some_and(|given| !CAUSES.contains(&given)) {
        return Err(Failure::say(USAGE));
    }
    let spawn = worker_spawner(ctx.env, own_command(ctx));

    begin_removal(
        ctx.env,
        name,
        &Begin {
            previous: None,
            landing: Landing::Stay,
            cause,
        },
        &BeginIo {
            now_ms: ctx.now_ms,
            mux: session,
            spawn: &spawn,
        },
    )
    .map_err(|fault| Failure::say(fault.to_string()))
}
