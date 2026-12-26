//! `overbridge rm <name> --begin [--cause <cause>]`: refuse on unsaved work, mark removing, start the detached
//! worker.
//!
//! Never moves tabs: focus is the calling frontend's, so a daemon running this has no tab to leave.

use crate::args::parse;
use crate::failure::Failure;
use crate::hosted::SessionApi;
use crate::layout::own_command;
use crate::rm_begin::{Begin, BeginIo, Landing, begin_removal, worker_spawner};
use crate::rm_cache::held_value;
use crate::rm_unsaved::read_again;
use crate::{Ctx, Session};

const USAGE: &str = "usage: overbridge rm <name> --begin [--cause cleanup|kill|watching]";

/// The causes a frontend may credit a removal to.
const CAUSES: [&str; 3] = ["cleanup", "kill", "watching"];

/// `overbridge rm <name> --begin`.
pub(crate) fn run(ctx: &Ctx<'_>, session: &dyn Session, words: &[&str]) -> Result<(), Failure> {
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
            top: &|held| {
                let obd = ctx.obd.map(|api| -> &dyn SessionApi { api });

                held_value(obd, held)
                    .or_else(|| read_again(ctx.env, held, obd).map(serde_json::Value::Object))
            },
        },
    )
    .map_err(|fault| Failure::say(fault.to_string()))
}
