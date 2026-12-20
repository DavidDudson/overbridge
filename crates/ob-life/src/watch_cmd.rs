//! `watch effect <kind>`: the effects the watch tick asks for, with the workspace state they act on. JSON in on stdin, one JSON line
//! out: `{"ok":true,"value":...}` or `{"ok":false,"error":"..."}`.

use serde_json::{Value, json};

use crate::failure::Failure;
use crate::layout::own_command;
use crate::rm_begin::{Begin, BeginIo, Landing, begin_removal, worker_spawner};
use crate::send::type_into;
use crate::state::read_workspace;
use crate::thaw::thaw;
use crate::watch_deliver::deliver;
use crate::{Ctx, Session};
use ob_proto::state::WatchEntry;

/// Why an effect did not run, in the words its caller gets as `error`.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct EffectError(String);

/// The effects served here; any other kind is left to the next implementation.
const KINDS: &[&str] = &[
    "remove",
    "thaw",
    "nudge",
    "deliver",
    "local-review",
    "blockers",
];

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

fn field<'input>(input: &'input Value, name: &str) -> Result<&'input str, EffectError> {
    input
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| EffectError(format!("the effect needs `{name}`")))
}

/// Begin the removal of `ws`: the refusal when there is one, else null.
fn remove(ctx: &Ctx<'_>, session: &dyn Session, ws: &str) -> Value {
    let spawn = worker_spawner(ctx.env, own_command(ctx));
    let begun = begin_removal(
        ctx.env,
        ws,
        &Begin {
            previous: None,
            landing: Landing::IfFocused,
            cause: Some("watching"),
        },
        &BeginIo {
            now_ms: ctx.now_ms,
            mux: session,
            spawn: &spawn,
        },
    );

    match begun {
        Ok(()) => Value::Null,
        Err(refusal) => Value::String(refusal.to_string()),
    }
}

/// One effect over its parsed `input`.
fn effect(
    ctx: &mut Ctx<'_>,
    session: &dyn Session,
    kind: &str,
    input: &Value,
) -> Result<Value, EffectError> {
    if kind == "deliver" {
        let entry: WatchEntry =
            serde_json::from_value(input.get("entry").cloned().unwrap_or(Value::Null))
                .map_err(|fault| EffectError(format!("the effect needs a watch entry: {fault}")))?;

        return deliver(ctx, &entry, field(input, "prompt")?)
            .map(Value::String)
            .map_err(said);
    }
    if kind == "local-review" {
        return crate::watch_local_review::tick(ctx)
            .map(|frozen| Value::from(frozen))
            .map_err(said);
    }
    if kind == "blockers" {
        return crate::watch_blockers::tick(ctx)
            .map(|()| Value::Bool(true))
            .map_err(said);
    }
    let ws = field(input, "ws")?;

    match kind {
        "remove" => Ok(remove(ctx, session, ws)),
        "thaw" => {
            let record = read_workspace(ctx, ws).map_err(said)?;

            thaw(ctx, ws, &record, None).map_err(said)?;

            Ok(Value::Bool(true))
        }
        "nudge" => {
            type_into(ctx, ws, field(input, "prompt")?).map_err(said)?;

            Ok(Value::Bool(true))
        }
        other => Err(EffectError(format!("unknown watch effect {other}"))),
    }
}

/// `overbridge watch effect <kind>` for the kinds served here; any other command is handed back.
pub(crate) fn run(ctx: &mut Ctx<'_>, session: &dyn Session, words: &[&str]) -> Result<(), Failure> {
    let ["effect", kind] = words else {
        return Err(Failure::Fallback);
    };
    if !KINDS.contains(kind) {
        return Err(Failure::Fallback);
    }
    let text = (ctx.stdin)();
    let parsed: Result<Value, EffectError> = if text.trim().is_empty() {
        Ok(json!({}))
    } else {
        serde_json::from_str(&text).map_err(|fault| EffectError(fault.to_string()))
    };
    let reply = match parsed.and_then(|input| effect(ctx, session, kind, &input)) {
        Ok(value) => json!({ "ok": true, "value": value }),
        Err(error) => json!({ "ok": false, "error": error.to_string() }),
    };

    writeln!(ctx.out, "{reply}").map_err(|fault| Failure::say(fault.to_string()))
}
