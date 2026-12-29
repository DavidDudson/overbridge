//! `watch effect <kind>`: the watch tick's effects, with their workspace state. JSON on stdin; prints `{"ok":true,"value":...}` or `{"ok":false,"error":"..."}`.

use ob_ws::LaunchRole;
use serde_json::{Value, json};

use crate::failure::Failure;
use crate::icebox::{Freezing, Reclaim, freeze};
use crate::inbox_wake;
use crate::send::tell;
use crate::state::read_workspace;
use crate::watch_deliver::{
    deliver, deliver_to, notice_of, raise_causes, refuse_logged_out, refuse_paused,
};
use crate::watch_fault::{EffectError, remove_because, said};
use crate::{Ctx, Session};
use ob_fs::inbox::Notice;
use ob_proto::state::WatchEntry;
use ob_watch::Cause;

/// The effects served here; any other kind is left to the next implementation.
const KINDS: &[&str] = &[
    "remove",
    "nudge",
    "deliver",
    "local-review",
    "blockers",
    "armada",
    "reviews",
    "prs",
    "wake-deliver",
    "wake-icebox",
    "inbox-wake",
];

/// Keeps the armada effect inside the watch's time limit.
const ARMADA_STARTS_PER_BEAT: usize = 2;

fn field<'input>(input: &'input Value, name: &str) -> Result<&'input str, EffectError> {
    input
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| EffectError(format!("the effect needs `{name}`")))
}

/// The reasons of a watch message; none from an older server.
fn causes(input: &Value) -> Result<Vec<Cause>, EffectError> {
    input.get("causes").map_or_else(
        || Ok(Vec::new()),
        |found| {
            serde_json::from_value(found.clone())
                .map_err(|fault| EffectError(format!("the effect needs causes: {fault}")))
        },
    )
}

/// Begin the removal of `ws`: the refusal when there is one, else null.
fn remove(ctx: &Ctx<'_>, session: &dyn Session, ws: &str) -> Value {
    if let Err(held) = refuse_paused(ctx, ws) {
        return Value::String(held.to_string());
    }
    remove_because(ctx, session, ws, "watching").map_or(Value::Null, Value::String)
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

        return deliver(ctx, &entry, field(input, "prompt")?, &causes(input)?)
            .map(Value::String)
            .map_err(said);
    }
    if kind == "local-review" {
        return crate::watch_local_review::tick(ctx)
            .map(Value::from)
            .map_err(said);
    }
    if kind == "blockers" {
        return crate::watch_blockers::tick(ctx)
            .map(|()| Value::Bool(true))
            .map_err(said);
    }
    if kind == "armada" {
        if !crate::block::watch_enabled(ctx).map_err(said)? {
            return Ok(json!([]));
        }

        return crate::armada::tick::once(ctx, None, ARMADA_STARTS_PER_BEAT)
            .map(Value::from)
            .map_err(said);
    }
    if kind == "prs" {
        return crate::watch_prs::tick(ctx).map_err(said);
    }
    if kind == "reviews" {
        return crate::watch_review::tick(ctx, session).map_err(said);
    }
    let ws = field(input, "ws")?;

    match kind {
        "remove" => Ok(remove(ctx, session, ws)),
        "inbox-wake" => {
            let restart = input.get("restart").and_then(Value::as_bool) == Some(true);

            inbox_wake::wake(ctx, ws, restart)
                .map(Value::Bool)
                .map_err(said)
        }
        "wake-deliver" => {
            refuse_logged_out(ctx).map_err(said)?;
            refuse_paused(ctx, ws).map_err(said)?;

            deliver_to(ctx, ws, LaunchRole::CheckWake, field(input, "prompt")?, &[])
                .map(Value::String)
                .map_err(said)
        }
        "wake-icebox" => {
            let record = read_workspace(ctx, ws).map_err(said)?;

            freeze(
                ctx,
                ws,
                &record,
                &Freezing {
                    reason: "check-wait",
                    blocked: None,
                    next: field(input, "next")?,
                    reclaim: Reclaim::default(),
                    keeps_commits: false,
                },
            )
            .map_err(said)?;

            Ok(Value::Bool(true))
        }
        "nudge" => {
            refuse_paused(ctx, ws).map_err(said)?;
            let record = read_workspace(ctx, ws).map_err(said)?;
            let causes = causes(input)?;

            raise_causes(ctx, ws, &causes);
            // a nudge reaches an iceboxed workspace only with `watch.nudge-thaw`, and must count as a task to thaw it
            let notice = if record.get("iceboxed").is_some_and(|mark| !mark.is_null()) {
                notice_of(&causes)
            } else {
                Notice::Info
            };

            tell(ctx, ws, notice, field(input, "prompt")?).map_err(said)?;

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
