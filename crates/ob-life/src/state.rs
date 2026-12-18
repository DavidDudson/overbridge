//! `state.json` under its lock: the twins of `requireWs` and `withState` in `src/commands.ts` and `src/state.ts`.

use std::path::Path;

use serde_json::{Map, Value, json};

use ob_fs::{FsError, LockError, LockPolicy, SystemPace, UpdateError, read_json, update_json};

use crate::Ctx;
use crate::failure::Failure;

type Record = Map<String, Value>;

/// The workspace to act on: `--ws`, else the bound one; it must be in `state.json`.
pub(crate) fn require_ws(ctx: &Ctx<'_>, explicit: Option<&str>) -> Result<String, Failure> {
    let name = explicit
        .map(str::to_owned)
        .or_else(|| ctx.env.name.clone())
        .filter(|found| !found.is_empty())
        .ok_or_else(|| Failure::say("not inside a workspace; cd into one or pass --ws <name>"))?;
    let state: Option<Value> =
        read_json(&ctx.env.meta().join("state.json")).map_err(|_unreadable| Failure::Fallback)?;
    let known = match &state {
        None => false,
        Some(root) => root
            .get("workspaces")
            .and_then(Value::as_object)
            .ok_or(Failure::Fallback)?
            .contains_key(&name),
    };

    if known {
        Ok(name)
    } else {
        Err(Failure::say(format!("no workspace '{name}'")))
    }
}

/// A copy of workspace `name`'s record, read without the lock as `readState` does.
pub(crate) fn read_workspace(ctx: &Ctx<'_>, name: &str) -> Result<Record, Failure> {
    let state: Option<Value> =
        read_json(&ctx.env.meta().join("state.json")).map_err(|_unreadable| Failure::Fallback)?;
    let missing = || Failure::say(format!("no workspace '{name}'"));
    let root = state.ok_or_else(missing)?;
    let found = root
        .get("workspaces")
        .and_then(Value::as_object)
        .ok_or(Failure::Fallback)?
        .get(name)
        .ok_or_else(missing)?;

    found.as_object().cloned().ok_or(Failure::Fallback)
}

/// The agent a record runs; Claude for one with none.
pub(crate) fn agent_of(record: &Record) -> Result<String, Failure> {
    match record.get("agent") {
        None | Some(Value::Null) => Ok("claude".to_owned()),
        Some(Value::String(agent)) => Ok(agent.clone()),
        Some(Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
            Err(Failure::Fallback)
        }
    }
}

/// The parsed `state.json`, read without the lock; none when there is no file.
pub(crate) fn read_state_value(ctx: &Ctx<'_>) -> Result<Option<Value>, Failure> {
    read_json(&ctx.env.meta().join("state.json")).map_err(|_unreadable| Failure::Fallback)
}

/// The workspace record `name` in `state`, or TypeScript's `no workspace` failure.
pub(crate) fn workspace<'state>(
    state: &'state mut Value,
    name: &str,
) -> Result<&'state mut Record, Failure> {
    state
        .get_mut("workspaces")
        .and_then(Value::as_object_mut)
        .ok_or(Failure::Fallback)?
        .get_mut(name)
        .ok_or_else(|| Failure::say(format!("no workspace '{name}'")))?
        .as_object_mut()
        .ok_or(Failure::Fallback)
}

/// Whether JavaScript would list `key` before the others of an object: a canonical array index.
fn integer_like(key: &str) -> bool {
    !key.is_empty()
        && key.chars().all(|digit| digit.is_ascii_digit())
        && (key == "0" || !key.starts_with('0'))
}

/// The repos a workspace record holds, in the order JavaScript lists them; an integer-like name is TypeScript's.
pub(crate) fn repo_names(record: &Record) -> Result<Vec<String>, Failure> {
    let repos = record
        .get("repos")
        .and_then(Value::as_object)
        .ok_or(Failure::Fallback)?;

    if repos.keys().any(|key| integer_like(key)) {
        return Err(Failure::Fallback);
    }

    Ok(repos.keys().cloned().collect())
}

/// Read, change and write `state.json` under its lock; nothing is written when `change` fails.
pub(crate) fn with_state<Out>(
    ctx: &mut Ctx<'_>,
    change: impl FnOnce(&mut Ctx<'_>, &mut Value) -> Result<Out, Failure>,
) -> Result<Out, Failure> {
    let meta = ctx.env.meta();

    update_state(&meta, |state| change(ctx, state))
}

/// `with_state` for a caller with no `Ctx`: the state under the metadata folder `meta`.
pub(crate) fn update_state<Out>(
    meta: &Path,
    change: impl FnOnce(&mut Value) -> Result<Out, Failure>,
) -> Result<Out, Failure> {
    let done = update_json(
        &meta.join("state.json"),
        (&meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        || json!({"version": 1, "workspaces": {}}),
        change,
    );

    match done {
        Ok(out) => Ok(out),
        Err(UpdateError::Aborted(failure)) => Err(failure),
        Err(UpdateError::Fs(FsError::Lock(held @ LockError::Held { .. }))) => {
            Err(Failure::say(held.to_string()))
        }
        Err(UpdateError::Fs(_)) => Err(Failure::Fallback),
    }
}
