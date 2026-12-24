//! `state.json` as a launch reads it: without the lock.

use serde_json::{Map, Value};

use ob_cli::Env;
use ob_fs::read_json;

use crate::failure::Failure;

pub type Record = Map<String, Value>;

#[must_use]
pub const fn describe(value: Option<&Value>) -> &'static str {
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

/// # Errors
/// A [`Failure`] saying why it could not be done.
pub fn workspaces_of(root: &Value) -> Result<&Record, Failure> {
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

/// # Errors
/// There is no such workspace, or `state.json` is not what it should be.
pub fn read_workspace(env: &Env, name: &str) -> Result<Record, Failure> {
    let state = read_state_value(env)?;
    let missing = || Failure::say(format!("no workspace '{name}'"));
    let root = state.ok_or_else(missing)?;
    let found = workspaces_of(&root)?.get(name).ok_or_else(missing)?;

    record_of(found).cloned()
}

fn record_of(found: &Value) -> Result<&Record, Failure> {
    found.as_object().ok_or_else(|| {
        Failure::say(format!(
            "state record is {}, not a mapping",
            describe(Some(found))
        ))
    })
}

/// Claude for a record with none.
///
/// # Errors
///
/// A [`Failure`] saying why it could not be done.
pub fn agent_of(record: &Record) -> Result<String, Failure> {
    match record.get("agent") {
        None | Some(Value::Null) => Ok("claude".to_owned()),
        Some(Value::String(agent)) => Ok(agent.clone()),
        Some(other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_))) => {
            Err(Failure::say(format!("state record has agent as {other}")))
        }
    }
}

/// None when there is no file.
///
/// # Errors
///
/// A [`Failure`] saying why it could not be done.
pub fn read_state_value(env: &Env) -> Result<Option<Value>, Failure> {
    read_json(&env.meta().join("state.json"))
        .map_err(|unreadable| Failure::say(format!("state.json: {unreadable}")))
}

/// JavaScript lists array-index keys (canonical integers below 2^32 - 1) ahead of an object's other keys.
fn array_index(key: &str) -> Option<u32> {
    let canonical = key == "0" || !key.starts_with('0');

    key.parse::<u32>()
        .ok()
        .filter(|index| canonical && *index < u32::MAX && index.to_string() == key)
}

/// JavaScript's `Object.keys` order: integer-like names ascending, then the rest as written.
#[must_use]
pub fn js_key_order(map: &Record) -> Vec<&String> {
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

/// In JavaScript's `Object.keys` order: integer-like names ascending, then the rest as written.
///
/// # Errors
///
/// A [`Failure`] saying why it could not be done.
pub fn repo_names(record: &Record) -> Result<Vec<String>, Failure> {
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
