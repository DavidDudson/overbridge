use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ob_fs::{read_json, write_atomic};
use ob_proto::state::State;
use ob_watch::read_main_status;
use serde_json::{Value, json};

const EVERY_MS: u64 = 300_000;

fn file(meta: &Path) -> PathBuf {
    meta.join("main-ci.json")
}

fn claimed(state: &State, slugs: &BTreeMap<String, Option<String>>) -> Vec<(String, String)> {
    state
        .workspaces
        .values()
        .flat_map(|work| work.repos.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|repo| Some((repo.clone(), slugs.get(repo)?.clone()?)))
        .collect()
}

pub(crate) fn refresh(
    meta: &Path,
    now: u64,
    state: &State,
    slugs: &BTreeMap<String, Option<String>>,
    run: impl FnOnce(&str) -> String,
) -> Option<bool> {
    let path = file(meta);
    let stored = read_json::<Value>(&path).ok().flatten();
    let number = |key: &str| stored.as_ref()?.get(key)?.as_u64();
    let age = number("tried").map(|tried| now.saturating_sub(tried));

    if age.is_some_and(|age| age < EVERY_MS) {
        return None;
    }

    let repos = claimed(state, slugs);
    let wanted: Vec<String> = repos.iter().map(|(_, slug)| slug.clone()).collect();
    let found = read_main_status(&wanted, run);
    let read = found.is_some();
    let (at, rows) = found.map_or_else(
        || {
            let kept = stored
                .as_ref()
                .and_then(|value| value.get("repos")?.as_array().cloned());

            (number("at").unwrap_or(0), kept.unwrap_or_default())
        },
        |found| {
            let rows = repos
                .iter()
                .filter_map(|(repo, slug)| {
                    let mut row = serde_json::to_value(found.get(slug)?).ok()?;
                    row.as_object_mut()?.insert("repo".to_owned(), json!(repo));
                    Some(row)
                })
                .collect::<Vec<Value>>();

            (now, rows)
        },
    );
    let body = json!({ "at": at, "tried": now, "repos": rows }).to_string();

    if let Err(err) = write_atomic(&path, body.as_bytes()) {
        tracing::warn!("watch: could not write {}: {err}", path.display());
    }
    Some(read)
}

#[cfg(test)]
#[path = "main_ci_tests.rs"]
mod tests;
