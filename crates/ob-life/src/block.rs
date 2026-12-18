//! `overbridge block <name> --on <workspace>`: freeze a workspace until another merges (`block` in `src/block.ts`).
//!
//! `--on-pr` waits on a PR that GitHub reports, which is TypeScript's.

use serde_json::{Map, Value, json};

use crate::Ctx;
use crate::args::parse;
use crate::caller::current_caller;
use crate::failure::Failure;
use crate::icebox::{Freezing, Reclaim, freeze};
use crate::layout::ORCHESTRATION;
use crate::order::is_removing;
use crate::state::{read_state_value, read_workspace, require_ws};

const USAGE: &str =
    "usage: overbridge block <name> --on <workspace> | --on-pr <owner/name#n|PR url>";

type Record = Map<String, Value>;

fn is_orchestration(name: &str) -> bool {
    ORCHESTRATION.iter().any(|(tab, _pane)| *tab == name)
}

/// The workspaces of `state`.
fn workspaces(state: &Value) -> Result<&Map<String, Value>, Failure> {
    state
        .get("workspaces")
        .and_then(Value::as_object)
        .ok_or(Failure::Fallback)
}

/// The workspace `record` waits on, none when it waits on a PR or on nothing.
fn waits_on(record: &Value) -> Result<Option<String>, Failure> {
    let Some(blocked) = record.get("iceboxed").and_then(|mark| mark.get("blocked")) else {
        return Ok(None);
    };

    if blocked.get("onPr").is_some() {
        return Ok(None);
    }
    let name = blocked
        .get("on")
        .and_then(|on| on.get("ws"))
        .and_then(Value::as_str)
        .ok_or(Failure::Fallback)?;

    Ok(Some(name.to_owned()))
}

/// Why `ws` cannot be blocked on `on`. Follows the chain of blocks so two workspaces never wait on each other.
fn refusal(ctx: &Ctx<'_>, state: &Value, ws: &str, on: &str) -> Result<Option<String>, Failure> {
    if ws == on {
        return Ok(Some(format!("{ws} cannot be blocked on itself")));
    }
    if is_orchestration(ws) || is_orchestration(on) {
        return Ok(Some(
            "an orchestration tab can neither be blocked nor block".to_owned(),
        ));
    }
    let all = workspaces(state)?;
    let Some(blocker) = all.get(on) else {
        return Ok(Some(format!("no workspace '{on}' to wait on")));
    };
    let record = blocker.as_object().ok_or(Failure::Fallback)?;

    if is_removing(record, ctx.now_ms) {
        return Ok(Some(format!("{on} is being removed")));
    }
    let mut at = Some(on.to_owned());
    let mut hops = 0;

    while let Some(name) = at
        && hops <= all.len()
    {
        if name == ws {
            return Ok(Some(format!(
                "{on} is itself waiting on {ws}: a cycle would never thaw"
            )));
        }
        at = match all.get(&name) {
            Some(next) => waits_on(next)?,
            None => None,
        };
        hops = hops.saturating_add(1);
    }

    Ok(None)
}

/// The blocker's claim to remember: its single claimed branch, whose PR the sweep watches.
fn blocker_of(record: &Record, on: &str) -> Result<(Value, String), Failure> {
    let claims = record
        .get("repos")
        .and_then(Value::as_object)
        .ok_or(Failure::Fallback)?;
    let mut branched = Vec::new();

    for (repo, claim) in claims {
        match claim.get("branch") {
            None | Some(Value::Null) => {}
            Some(Value::String(name)) if name.is_empty() => {}
            Some(Value::String(name)) => branched.push((repo, name, claim.get("pr"))),
            Some(_other) => return Err(Failure::Fallback),
        }
    }
    let [(repo, branch, pr)] = branched.as_slice() else {
        return Ok((json!({"ws": on}), on.to_owned()));
    };
    let mut blocker = json!({"ws": on, "repo": repo, "branch": branch});
    let mut label = format!("{on} ({repo}:{branch}");

    match pr {
        None | Some(Value::Null) => {}
        Some(number) => {
            let number = number.as_u64().ok_or(Failure::Fallback)?;

            if number != 0 {
                if let Some(fields) = blocker.as_object_mut() {
                    fields.insert("pr".to_owned(), json!(number));
                }
                label.push_str(" #");
                label.push_str(&number.to_string());
            }
        }
    }
    label.push(')');

    Ok((blocker, label))
}

/// `overbridge block`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["on", "on-pr"], &[])?;
    let (on, on_pr) = (parsed.value("on"), parsed.value("on-pr"));
    let [asked] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };

    if on.is_some() == on_pr.is_some() {
        return Err(Failure::say(USAGE));
    }
    let ws = require_ws(ctx, Some(asked))?;
    let caller = current_caller(ctx)?;

    if caller.agent && caller.ws.as_deref() != Some(ws.as_str()) && !caller.is_orchestrator() {
        return Err(Failure::say("an agent can block only its own workspace"));
    }
    let Some(on) = on else {
        return Err(Failure::Fallback);
    };
    let on = require_ws(ctx, Some(on))?;
    let state = read_state_value(ctx)?.ok_or(Failure::Fallback)?;

    if let Some(why) = refusal(ctx, &state, &ws, &on)? {
        return Err(Failure::say(why));
    }
    let record = read_workspace(ctx, &ws)?;

    if let Some(mark) = record.get("iceboxed").filter(|mark| !mark.is_null()) {
        let kind = if mark
            .get("blocked")
            .is_some_and(|blocked| !blocked.is_null())
        {
            "blocked"
        } else {
            "iceboxed"
        };

        return Err(Failure::say(format!("{ws} is already {kind}")));
    }
    let on_record = read_workspace(ctx, &on)?;
    let (blocker, label) = blocker_of(&on_record, &on)?;
    let next = format!(
        "You are blocked on {label}; overbridge thaws you when it merges. If you were thawed by hand, check whether it has, then carry on"
    );
    let path = freeze(
        ctx,
        &ws,
        &record,
        &Freezing {
            reason: "blocked",
            blocked: Some(json!({"on": blocker})),
            next: &next,
            reclaim: Reclaim::default(),
        },
    )?;

    writeln!(
        ctx.out,
        "blocked {ws} on {on}; handoff at {path}; it thaws when {on} merges"
    )
    .map_err(|_closed| Failure::Fallback)
}
