//! `overbridge watch ls | rm <ref> | toggle <ref>`: the watched PRs, and stopping or pausing one.
//!
//! `tick`, `wake` and the internal `effect` are not here yet, so `ob` routes only the three words that are.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use ob_env::Env;
use ob_fs::{LockPolicy, SystemPace, UpdateError, update_json};
use ob_ids::RepoSlug;
use ob_machine::reclaim_run::iso;
use ob_proto::state_view::Workspaces;
use serde_json::{Map, Value, json};

use crate::{Exit, Io, Machine};

const USAGE: &str = "usage: overbridge watch [ls|tick|rm <owner/repo#number>|toggle <owner/repo#number>|wake <owner/repo#number>]";

/// Why a `watch` word did not run: the words after `overbridge: `.
#[derive(Debug)]
struct Refusal(String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

impl std::error::Error for Refusal {}

fn say(text: impl Into<String>) -> Refusal {
    Refusal(text.into())
}

/// `owner/repo#number`, as `parseRef` of `src/pr-panel-actions.ts` reads it.
fn parse_ref(text: &str) -> Option<(&str, u64)> {
    let (repo, digits) = text.split_once('#')?;

    if repo.parse::<RepoSlug>().is_err()
        || digits.is_empty()
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }

    Some((repo, digits.parse().ok()?))
}

fn ref_of(text: &str) -> Result<(&str, u64), Refusal> {
    parse_ref(text).ok_or_else(|| {
        say(format!(
            "not a PR reference: {text}. Pass owner/repo#number"
        ))
    })
}

/// A field as a JavaScript template prints it: a missing one is `undefined`.
fn shown(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

/// Whether JavaScript counts the field true.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Number(number)) => number.as_f64().is_some_and(|float| float != 0.0),
        Some(_) => true,
    }
}

fn read_json(path: &Path) -> Result<Option<Value>, Refusal> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|err| say(format!("{}: {err}", path.display()))),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(say(format!("{}: {err}", path.display()))),
    }
}

fn entries(value: Option<&Value>) -> impl Iterator<Item = (&String, &Value)> {
    value.and_then(Value::as_object).into_iter().flatten()
}

fn row(key: &str, entry: &Value, workspaces: Option<Workspaces<'_>>) -> String {
    let live = if truthy(workspaces.and_then(|all| all.fields().get(&shown(entry.get("ws"))))) {
        "live"
    } else {
        "removed"
    };
    let fired = if truthy(entry.get("firedAt")) {
        let kind = entry.get("firedFor").filter(|value| !value.is_null());

        format!(
            "  last: {} at {}",
            kind.map_or_else(|| "trigger".to_owned(), |value| shown(Some(value))),
            shown(entry.get("firedAt"))
        )
    } else {
        String::new()
    };
    let paused = if truthy(entry.get("paused")) {
        format!("  paused {}", shown(entry.get("paused")))
    } else {
        String::new()
    };
    let failing = if truthy(entry.get("failure")) {
        let since = entry
            .get("failedAt")
            .filter(|value| !value.is_null())
            .map_or_else(|| "?".to_owned(), |value| shown(Some(value)));

        format!("  FAILING since {since}: {}", shown(entry.get("failure")))
    } else {
        String::new()
    };

    format!(
        "{key}  {} ({live}) {}  noticed {}{fired}{paused}{failing}",
        shown(entry.get("ws")),
        shown(entry.get("branch")),
        shown(entry.get("noticedAt"))
    )
}

/// One line per watched PR, then what the last tick and the nudges flagged.
fn list(state: &Value, workspaces: Option<Workspaces<'_>>, gaps: &Value) -> String {
    let mut lines: Vec<String> = entries(state.get("watching"))
        .map(|(key, entry)| row(key, entry, workspaces))
        .collect();

    if lines.is_empty() {
        lines.push("no watched PRs".to_owned());
    }

    lines.extend(entries(state.get("nudges")).filter(|(_, nudge)| truthy(nudge.get("flagged"))).map(|(key, nudge)| {
        format!(
            "STUCK  {key}: the same needs after {} nudges (since {}). The watch stopped nudging it",
            shown(nudge.get("count")),
            shown(nudge.get("flagged"))
        )
    }));
    lines.extend(
        gaps.get("duplicates")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|dupe| {
                format!(
                    "DUPLICATE  {} repeats {}",
                    shown(dupe.get("ws")),
                    shown(dupe.get("of"))
                )
            }),
    );

    if truthy(gaps.get("error")) {
        lines.push(format!(
            "WATCH BLIND  {} (as of {})",
            shown(gaps.get("error")),
            shown(gaps.get("at"))
        ));
    }

    lines.extend(
        gaps.get("notWatched")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|gap| {
                format!(
                    "NOT WATCHED  {}: {}",
                    shown(gap.get("key")),
                    shown(gap.get("reason"))
                )
            }),
    );

    lines.join("\n")
}

fn ls(env: &Env, machine: Machine<'_>) -> Result<String, Refusal> {
    let meta = env.meta();
    let found = read_json(&meta.join("state.json"))?;
    let workspaces = found
        .as_ref()
        .map(|state| {
            let all = Workspaces::of(state)?;
            all.fields()
                .keys()
                .try_for_each(|name| all.record(name).map(drop))
                .map(|()| all)
        })
        .transpose()
        .map_err(|error| say(error.to_string()))?;
    let state = found.as_ref().unwrap_or(&Value::Null);
    let Some(view) = machine() else {
        return Ok(format!(
            "{}\nWATCH UNKNOWN  the server is not answering",
            list(state, workspaces, &Value::Null)
        ));
    };

    Ok(list(
        state,
        workspaces,
        view.get("watch").unwrap_or(&Value::Null),
    ))
}

/// Run `change` on `state.json` under its lock; nothing is written when it fails.
fn with_state(
    env: &Env,
    change: impl FnOnce(&mut Map<String, Value>) -> Result<String, Refusal>,
) -> Result<String, Refusal> {
    let meta = env.meta();
    let done = update_json(
        &meta.join("state.json"),
        (&meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        || json!({"version": 1, "workspaces": {}}),
        |state: &mut Value| {
            state
                .as_object_mut()
                .map_or_else(|| Err(say("state.json: expected a mapping")), change)
        },
    );

    match done {
        Ok(text) => Ok(text),
        Err(UpdateError::Aborted(refusal)) => Err(refusal),
        Err(other) => Err(say(format!("state.json: {other}"))),
    }
}

fn rm(env: &Env, key: &str) -> Result<String, Refusal> {
    with_state(env, |state| {
        let was = state
            .get_mut("watching")
            .and_then(Value::as_object_mut)
            .is_some_and(|watching| {
                truthy(watching.get(key)) && watching.shift_remove(key).is_some()
            });

        if !was {
            return Err(say(format!(
                "{key} is not watched. `overbridge watch ls` lists the watched PRs"
            )));
        }

        // without the opt-out, the next tick would watch the same finished workspace again
        let mut keys: Vec<Value> = state
            .get("unwatched")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let named = Value::String(key.to_owned());

        if !keys.contains(&named) {
            keys.push(named);
        }
        state.insert("unwatched".to_owned(), Value::Array(keys));

        Ok(format!("stopped watching {key}"))
    })
}

fn toggle(env: &Env, text: &str, now_ms: u64) -> Result<String, Refusal> {
    let (repo, number) = ref_of(text)?;
    let want = format!("{repo}#{number}");
    let at = iso(now_ms.to_string().parse().unwrap_or(0.0));

    with_state(env, |state| {
        let watched = state
            .get("watching")
            .and_then(Value::as_object)
            .and_then(|watching| {
                watching
                    .keys()
                    .find(|key| key.eq_ignore_ascii_case(&want))
                    .cloned()
            });

        if let Some(key) = watched
            && let Some(entry) = state
                .get_mut("watching")
                .and_then(Value::as_object_mut)
                .and_then(|watching| watching.get_mut(&key))
                .and_then(Value::as_object_mut)
        {
            if entry.contains_key("paused") {
                entry.shift_remove("paused");

                return Ok(format!("watching {key} again"));
            }
            entry.insert("paused".to_owned(), Value::String(at));

            return Ok(format!("paused watching {key}"));
        }

        let opted_out = state
            .get("unwatched")
            .and_then(Value::as_array)
            .and_then(|keys| {
                keys.iter()
                    .filter_map(Value::as_str)
                    .find(|key| key.eq_ignore_ascii_case(&want))
                    .map(str::to_owned)
            });

        if let Some(key) = opted_out {
            if let Some(keys) = state.get_mut("unwatched").and_then(Value::as_array_mut) {
                keys.retain(|candidate| candidate.as_str() != Some(key.as_str()));
            }

            return Ok(format!(
                "{key} is watched again once its workspace finishes"
            ));
        }

        Ok(format!(
            "{want} is not watched. The watch takes a PR once its workspace finishes with it open"
        ))
    })
}

/// Run `args` (the words after `watch`).
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>, machine: Machine<'_>) -> Exit {
    let answer = match args {
        ["ls"] => ls(env, machine),
        ["rm", key] => rm(env, key),
        ["toggle", text] => toggle(env, text, io.now_ms),
        _ => Err(say(USAGE)),
    };

    match answer {
        Ok(text) => match writeln!(io.out, "{text}") {
            Ok(()) => Exit::Code(0),
            Err(_) => Exit::Code(1),
        },
        Err(refusal) => {
            let _written = writeln!(io.err, "overbridge: {refusal}");

            Exit::Code(1)
        }
    }
}
