//! `state.json` under its lock: the twins of `requireWs` and `withState` in `src/commands.ts` and `src/state.ts`.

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
    let state: Option<Value> = read_state_value(ctx)?;
    let known = match &state {
        None => false,
        Some(root) => workspaces_of(root)?
            .get(&name)
            .is_some_and(|record| !record.is_null()),
    };

    if known {
        Ok(name)
    } else {
        Err(Failure::say(format!("no workspace '{name}'")))
    }
}

/// What `describeValue` in `src/util.ts` calls `value`, for an error about a value that should have been something else.
pub(crate) const fn describe(value: Option<&Value>) -> &'static str {
    match value {
        None => "missing",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "a boolean",
        Some(Value::Number(_)) => "a number",
        Some(Value::String(_)) => "a string",
        Some(Value::Array(_)) => "an array",
        Some(Value::Object(_)) => "an object",
    }
}

/// The `workspaces` mapping of a parsed `state.json`, worded as `tryReadState` words a file that is not one.
pub(crate) fn workspaces_of(root: &Value) -> Result<&Record, Failure> {
    let Some(top) = root.as_object() else {
        return Err(Failure::say(format!(
            "state.json: expected a mapping, got {}",
            describe(Some(root))
        )));
    };

    top.get("workspaces")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            Failure::say(format!(
                "state.json: workspaces is {}, not a mapping",
                describe(top.get("workspaces"))
            ))
        })
}

/// A copy of workspace `name`'s record, read without the lock as `readState` does.
pub(crate) fn read_workspace(ctx: &Ctx<'_>, name: &str) -> Result<Record, Failure> {
    let state = read_state_value(ctx)?;
    let missing = || Failure::say(format!("no workspace '{name}'"));
    let root = state.ok_or_else(missing)?;
    let found = workspaces_of(&root)?.get(name).ok_or_else(missing)?;

    record_of(found).cloned()
}

/// `found` as a workspace record, worded as `workspaceFault` words one that is not a mapping.
fn record_of(found: &Value) -> Result<&Record, Failure> {
    found.as_object().ok_or_else(|| {
        Failure::say(format!(
            "state record is {}, not a mapping",
            describe(Some(found))
        ))
    })
}

/// The agent a record runs; Claude for one with none.
pub(crate) fn agent_of(record: &Record) -> Result<String, Failure> {
    match record.get("agent") {
        None | Some(Value::Null) => Ok("claude".to_owned()),
        Some(Value::String(agent)) => Ok(agent.clone()),
        Some(other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_))) => {
            Err(Failure::say(format!("state record has agent as {other}")))
        }
    }
}

/// The parsed `state.json`, read without the lock; none when there is no file.
pub(crate) fn read_state_value(ctx: &Ctx<'_>) -> Result<Option<Value>, Failure> {
    read_json(&ctx.env.meta().join("state.json"))
        .map_err(|unreadable| Failure::say(format!("state.json: {unreadable}")))
}

/// The workspace record `name` in `state`, or TypeScript's `no workspace` failure.
pub(crate) fn workspace<'state>(
    state: &'state mut Value,
    name: &str,
) -> Result<&'state mut Record, Failure> {
    workspaces_of(state)?;
    let found = state
        .get_mut("workspaces")
        .and_then(Value::as_object_mut)
        .and_then(|all| all.get_mut(name))
        .ok_or_else(|| Failure::say(format!("no workspace '{name}'")))?;
    let shown = describe(Some(found));

    found
        .as_object_mut()
        .ok_or_else(|| Failure::say(format!("state record is {shown}, not a mapping")))
}

/// The array index JavaScript lists `key` by ahead of the other keys of an object, if it is one: a canonical integer below 2^32 - 1.
fn array_index(key: &str) -> Option<u32> {
    let canonical = key == "0" || !key.starts_with('0');

    key.parse::<u32>()
        .ok()
        .filter(|index| canonical && *index < u32::MAX && index.to_string() == key)
}

/// The keys of `map` in the order JavaScript lists them (`Object.keys`): integer-like names ascending, then the rest as written.
pub(crate) fn js_key_order(map: &Record) -> Vec<&String> {
    let mut numbered: Vec<(u32, &String)> = map
        .keys()
        .filter_map(|key| array_index(key).map(|index| (index, key)))
        .collect();
    numbered.sort_by_key(|(index, _key)| *index);
    let named = map.keys().filter(|key| array_index(key).is_none());

    numbered
        .into_iter()
        .map(|(_index, key)| key)
        .chain(named)
        .collect()
}

/// A workspace record as the tab lists read it: a value that is not a mapping holds no field, so it reads as an empty record.
pub(crate) fn mapping_or_empty(value: Option<&Value>) -> Record {
    value
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// The claims of a workspace record, worded as `repo_names` words a record whose `repos` is not a mapping.
pub(crate) fn repos_of_mut(record: &mut Record) -> Result<&mut Record, Failure> {
    repo_names(record)?;

    record
        .get_mut("repos")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| Failure::say("state record has no repos"))
}

/// The repos a workspace record holds, in the order JavaScript lists them: integer-like names ascending, then the rest as written.
pub(crate) fn repo_names(record: &Record) -> Result<Vec<String>, Failure> {
    let repos = match record.get("repos") {
        Some(Value::Object(repos)) => repos,
        Some(other) => {
            return Err(Failure::say(format!(
                "state record has repos as {}",
                describe(Some(other))
            )));
        }
        None => return Err(Failure::say("state record has no repos")),
    };
    Ok(js_key_order(repos).into_iter().cloned().collect())
}

/// Read, change and write `state.json` under its lock; nothing is written when `change` fails.
pub(crate) fn with_state<Out>(
    ctx: &mut Ctx<'_>,
    change: impl FnOnce(&mut Ctx<'_>, &mut Value) -> Result<Out, Failure>,
) -> Result<Out, Failure> {
    let meta = ctx.env.meta();
    let done = update_json(
        &meta.join("state.json"),
        (&meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        || json!({"version": 1, "workspaces": {}}),
        |state: &mut Value| change(ctx, state),
    );

    match done {
        Ok(out) => Ok(out),
        Err(UpdateError::Aborted(failure)) => Err(failure),
        Err(UpdateError::Fs(FsError::Lock(held @ LockError::Held { .. }))) => {
            Err(Failure::say(held.to_string()))
        }
        Err(UpdateError::Fs(fault)) => Err(Failure::say(format!("state.json: {fault}"))),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn fault(result: Result<impl std::fmt::Debug, Failure>) -> String {
        match result {
            Err(failure) => failure.to_string(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn odd_state_is_worded_as_the_typescript_checks_word_it() {
        assert_eq!(
            fault(workspaces_of(&json!([])).map(|_| ())),
            "state.json: expected a mapping, got an array"
        );
        assert_eq!(
            fault(workspaces_of(&json!({"workspaces": null})).map(|_| ())),
            "state.json: workspaces is null, not a mapping"
        );
        assert_eq!(
            fault(workspaces_of(&json!({})).map(|_| ())),
            "state.json: workspaces is missing, not a mapping"
        );
        assert_eq!(
            fault(workspace(&mut json!({"workspaces": {"w1": 5}}), "w1").map(|_| ())),
            "state record is a number, not a mapping"
        );
        assert_eq!(fault(repo_names(&Map::new())), "state record has no repos");
        assert_eq!(
            fault(repo_names(
                &json!({"repos": "x"})
                    .as_object()
                    .cloned()
                    .unwrap_or_default()
            )),
            "state record has repos as a string"
        );
        assert_eq!(
            fault(agent_of(
                &json!({"agent": 5}).as_object().cloned().unwrap_or_default()
            )),
            "state record has agent as 5"
        );
    }

    #[test]
    fn repos_list_as_javascript_lists_them() {
        let record =
            json!({"repos": {"b": {}, "10": {}, "a": {}, "2": {}, "01": {}, "4294967295": {}}});
        let record = record.as_object().cloned().unwrap_or_default();

        assert_eq!(
            repo_names(&record).unwrap_or_default(),
            ["2", "10", "b", "a", "01", "4294967295"]
        );
    }
}
