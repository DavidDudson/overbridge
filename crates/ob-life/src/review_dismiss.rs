//! `overbridge review dismiss [--ws name]`: stop reviewing a PR. The review environment is removed and its request is not opened again.
//! Removing a review environment with `rm` keeps it closed the same way. The sweep forgets it once the request is gone.

use std::path::Path;

use ob_cli::Env;
use serde_json::{Value, json};

use crate::args::parse;
use crate::failure::Failure;
use crate::hosted::SessionApi;
use crate::rm_cache::held_value;
use crate::state::{record_in, update_state};
use crate::{Begin, BeginIo, Io, begin_removal, worker_spawner};

const USAGE: &str = "usage: overbridge review dismiss [--ws <name>]";
const USER_ONLY: &str = "posting, approving and dismissing a review are the user's: run this from a terminal outside Claude";
const NAMELESS: &str = "name a review environment with --ws <name>";

/// The key a review request goes by in `reviewDismissed`: the lower-cased `owner/name` and the PR number.
fn review_key(slug: &str, pr: i64) -> String {
    format!("{}#{pr}", slug.to_lowercase())
}

/// The key of the review environment `ws` holds in `state`; none when it holds none or the record is not that shape.
fn key_of(state: &Value, ws: &str) -> Option<String> {
    let review = record_in(state, ws)?.get("review")?;

    Some(review_key(
        review.get("slug")?.as_str()?,
        review.get("pr")?.as_i64()?,
    ))
}

/// The key of the review environment `ws` holds now; read it before a removal drops the record.
pub(crate) fn held_key(meta: &Path, ws: &str) -> Option<String> {
    let state: Value = ob_fs::read_json(&meta.join("state.json")).ok().flatten()?;

    key_of(&state, ws)
}

/// Keeps the request `key` closed; true when it was not already.
pub(crate) fn keep_closed(meta: &Path, key: &str) -> Result<bool, Failure> {
    update_state(meta, |current| {
        let before = current.get("reviewDismissed").cloned();

        dismiss_in(current, key);

        Ok(current.get("reviewDismissed") != before.as_ref())
    })
}

/// Runs `remove` with the request `key` already closed, so no tick in between opens it again.
/// A refused removal leaves the request as it was.
pub(crate) fn closing<Out>(
    meta: &Path,
    key: Option<&str>,
    remove: impl FnOnce() -> Result<Out, Failure>,
) -> Result<Out, Failure> {
    let added = match key {
        Some(key) => keep_closed(meta, key)?.then_some(key),
        None => None,
    };
    let removed = remove();

    if let (Err(_), Some(key)) = (&removed, added) {
        update_state(meta, |current| {
            forget_in(current, &[key.to_owned()]);

            Ok(())
        })?;
    }

    removed
}

/// `state` without `keys` among its dismissed requests.
pub(crate) fn forget_in(state: &mut Value, keys: &[String]) {
    if let Some(kept) = state
        .get_mut("reviewDismissed")
        .and_then(Value::as_array_mut)
    {
        kept.retain(|seen| !keys.iter().any(|key| seen.as_str() == Some(key)));
    }
}

/// `state` with `key` among its dismissed requests, once.
fn dismiss_in(state: &mut Value, key: &str) {
    let Some(top) = state.as_object_mut() else {
        return;
    };
    let mut kept: Vec<Value> = top
        .get("reviewDismissed")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    if !kept.iter().any(|seen| seen.as_str() == Some(key)) {
        kept.push(json!(key));
    }
    top.insert("reviewDismissed".to_owned(), Value::Array(kept));
}

fn dismiss(env: &Env, words: &[&str], io: &mut Io<'_>) -> Result<(), Failure> {
    let parsed = parse(words, &["ws"], &[])?;

    if !parsed.positionals.is_empty() {
        return Err(Failure::say(USAGE));
    }

    if ob_proc::under_agent() {
        return Err(Failure::say(USER_ONLY));
    }
    let name = parsed
        .value("ws")
        .map(str::to_owned)
        .or_else(|| env.name.clone())
        .filter(|found| !found.is_empty())
        .ok_or_else(|| Failure::say(NAMELESS))?;
    let state: Value = ob_fs::read_json(&env.meta().join("state.json"))
        .map_err(|unreadable| Failure::say(format!("state.json: {unreadable}")))?
        .unwrap_or(Value::Null);
    let key = key_of(&state, &name)
        .ok_or_else(|| Failure::say(format!("{name} is not a review environment")))?;
    let own = vec![
        std::env::current_exe()
            .map_or_else(|_gone| "ob".to_owned(), |path| path.display().to_string()),
    ];
    let spawn = worker_spawner(env, own);
    let begun = begin_removal(
        env,
        &name,
        &Begin {
            cause: Some("cleanup"),
        },
        &BeginIo {
            now_ms: io.now_ms,
            spawn: &spawn,
            top: &|held| held_value(io.obd.map(|api| -> &dyn SessionApi { api }), held),
        },
    );

    // a refusal is the answer, not a failure; only a removal that is under way stops the request coming back
    if let Err(refusal) = begun {
        drop(writeln!(io.out, "{refusal}"));

        return Ok(());
    }
    keep_closed(&env.meta(), &key)?;
    drop(writeln!(io.out, "dismissed {name}"));

    Ok(())
}

/// `overbridge review dismiss`: the exit code.
pub(crate) fn run(env: &Env, words: &[&str], io: &mut Io<'_>) -> i32 {
    match dismiss(env, words, io) {
        Ok(()) => 0,
        Err(Failure::Message(text)) => {
            drop(writeln!(io.err, "overbridge: {text}"));
            1
        }
        Err(Failure::Reported | Failure::Fallback) => 1,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::{closing, dismiss_in, forget_in, key_of, review_key};
    use crate::failure::Failure;

    #[test]
    fn the_key_is_the_lower_cased_slug_and_the_number() {
        assert_eq!(review_key("Acme/App", 4), "acme/app#4");
    }

    #[test]
    fn a_review_environment_has_a_key_and_a_plain_one_has_none() {
        let state = json!({"workspaces": {"r": {"review": {"slug": "A/B", "pr": 7}}, "p": {}}});

        assert_eq!(key_of(&state, "r").as_deref(), Some("a/b#7"));
        assert_eq!(key_of(&state, "p"), None);
        assert_eq!(key_of(&state, "gone"), None);
    }

    #[test]
    fn a_refused_removal_leaves_only_what_was_dismissed_before()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("state.json"),
            r#"{"workspaces":{},"reviewDismissed":["a/b#1"]}"#,
        )?;
        let refuse = || Err::<(), _>(Failure::say("unsaved".to_owned()));

        for key in ["a/b#1", "a/b#2"] {
            drop(closing(dir.path(), Some(key), refuse));
        }
        let state: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join("state.json"))?)?;

        assert_eq!(state["reviewDismissed"], json!(["a/b#1"]));

        Ok(())
    }

    #[test]
    fn only_the_named_dismissals_are_forgotten() {
        let mut state = json!({"reviewDismissed": ["x/y#1", "a/b#7"]});

        forget_in(&mut state, &["x/y#1".to_owned()]);

        assert_eq!(state, json!({"reviewDismissed": ["a/b#7"]}));
    }

    #[test]
    fn a_request_is_dismissed_once() {
        let mut state = json!({"reviewDismissed": ["x/y#1"]});

        dismiss_in(&mut state, "a/b#7");
        dismiss_in(&mut state, "a/b#7");

        assert_eq!(state, json!({"reviewDismissed": ["x/y#1", "a/b#7"]}));
    }
}
