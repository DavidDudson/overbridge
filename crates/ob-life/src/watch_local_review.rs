//! `watch effect local-review`: freeze each workspace that has waited on the user's local review past the idle limit.

use crate::journal;
use ob_automation::Note;
use serde_json::{Map, Value};

use crate::Ctx;
use crate::failure::Failure;
use crate::icebox::{Freezing, Reclaim, freeze};
use crate::layout::ORCHESTRATION;
use crate::order::{awaits_local_review, is_removing, mark_approved, pid_alive};
use crate::state::{read_state_value, read_workspace, workspaces_of};
use crate::watch_fault::said;

/// The handoff's Next line for a workspace frozen for local review.
const NEXT: &str =
    "the user is reviewing this work locally. Wait for their approval before you push or open a PR";

type Record = Map<String, Value>;

/// The `at` of the agent's state file, in epoch ms.
pub(crate) fn agent_at(ctx: &Ctx<'_>, ws: &str) -> Option<u64> {
    let text = std::fs::read_to_string(ob_ws::agent_state_path(&ctx.env.meta(), ws)).ok()?;
    let raw: Value = serde_json::from_str(&text).ok()?;

    let at = raw.get("at")?;

    at.as_u64().or_else(|| {
        at.as_f64()
            .filter(|value| *value >= 0.0)
            .and_then(|value| format!("{:.0}", value.floor()).parse().ok())
    })
}

fn needs_review(ctx: &Ctx<'_>, record: &Record) -> bool {
    let repos = record.get("repos").and_then(Value::as_object);

    ob_config::needs_local_review(&ctx.env.root, repos.into_iter().flat_map(Map::keys))
}

/// Whether `record` has idled past `idle_minutes` while it waits on the review and nobody looks at it.
fn due(ctx: &Ctx<'_>, ws: &str, record: &Record, focused: Option<&str>, idle_minutes: u64) -> bool {
    let present = |key: &str| record.get(key).is_some_and(|value| !value.is_null());

    if ORCHESTRATION.iter().any(|(tab, _pane)| *tab == ws)
        || !present("localReview")
        || focused == Some(ws)
        || present("review")
        || present("admin")
        || present("iceboxed")
        || is_removing(record, ctx.now_ms)
        || !awaits_local_review(ctx, ws, record)
        || !needs_review(ctx, record)
    {
        return false;
    }
    let now = serde_json::Number::from(ctx.now_ms)
        .as_f64()
        .unwrap_or_default();
    let state = ob_ws::agent_state(&ctx.env.meta(), ws, now, &|pid| pid_alive(u64::from(pid)));
    let resting = ob_ws::at_rest(state.as_deref()) && state.is_some();

    resting
        && agent_at(ctx, ws).is_some_and(|at| {
            ctx.now_ms
                .checked_sub(at)
                .is_some_and(|age| age >= idle_minutes.saturating_mul(60_000))
        })
}

/// The workspaces frozen this pass.
pub(crate) fn tick(ctx: &mut Ctx<'_>) -> Result<Vec<String>, Failure> {
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"))
        .map_err(|error| Failure::say(error.to_string()))?;
    let settings = layers.to_json();
    let watch = settings.get("watch").unwrap_or(&Value::Null);

    let idle = watch
        .get("localReviewIdleMinutes")
        .and_then(Value::as_u64)
        .unwrap_or(30);
    let focused = if ctx.mux.in_session() {
        ctx.mux.current_tab()
    } else {
        None
    };
    let Some(root) = read_state_value(ctx)? else {
        return Ok(Vec::new());
    };
    let names: Vec<String> = workspaces_of(&root)?
        .iter()
        .filter(|(ws, record)| {
            record.as_object().is_some_and(|map| {
                !mark_approved(&root, ws, map) && due(ctx, ws, map, focused.as_deref(), idle)
            })
        })
        .map(|(ws, _record)| ws.clone())
        .collect();
    let mut frozen = Vec::new();

    for ws in names {
        let record = read_workspace(ctx, &ws)?;
        let how = Freezing {
            reason: "local review",
            blocked: None,
            next: NEXT,
            reclaim: Reclaim::default(),
            keeps_commits: true,
        };

        match freeze(ctx, &ws, &record, &how) {
            Ok(_handoff) => {
                let why = "it awaits your local review";
                journal(ctx).note(&Note::done(("watch", "freeze"), why).ws(&ws));
                frozen.push(ws);
            }
            Err(fault) => {
                let why = said(fault);

                drop(writeln!(
                    ctx.err,
                    "{ws} could not be iceboxed for local review: {why}"
                ));
                let why = format!("failed: {why}");
                journal(ctx).note(&Note::idle(("watch", "freeze"), &why).ws(&ws));
            }
        }
    }

    if frozen.is_empty() {
        journal(ctx).note(&Note::idle(
            ("watch", "local-review"),
            "no workspace froze for local review",
        ));
    }

    Ok(frozen)
}
