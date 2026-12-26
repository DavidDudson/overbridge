//! What the `watch effect` kinds share: how a failure is worded for the caller, and how one begins a removal.

use crate::failure::Failure;
use crate::hosted::SessionApi;
use crate::layout::own_command;
use crate::rm_begin::{Begin, BeginIo, Landing, begin_removal, worker_spawner};
use crate::rm_cache::held_value;
use crate::{Ctx, Session};

/// Why an effect did not run, in the words its caller gets as `error`.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct EffectError(pub(crate) String);

/// The words of a failure, as the caller's `error`.
pub(crate) fn said(failure: Failure) -> EffectError {
    match failure {
        Failure::Message(text) => EffectError(text),
        Failure::Reported => EffectError("the command failed".to_owned()),
        Failure::Fallback => EffectError(
            "state.json holds a workspace record of a shape this command does not read".to_owned(),
        ),
    }
}

/// Begin the removal of `ws` for `cause`: the refusal when there is one.
pub(crate) fn remove_because(
    ctx: &Ctx<'_>,
    session: &dyn Session,
    ws: &str,
    cause: &'static str,
) -> Option<String> {
    let spawn = worker_spawner(ctx.env, own_command(ctx));
    let begun = begin_removal(
        ctx.env,
        ws,
        &Begin {
            previous: None,
            landing: Landing::IfFocused,
            cause: Some(cause),
        },
        &BeginIo {
            now_ms: ctx.now_ms,
            mux: session,
            spawn: &spawn,
            top: &|held| held_value(ctx.obd.map(|api| -> &dyn SessionApi { api }), held),
        },
    );

    begun.err().map(|refusal| refusal.to_string())
}
