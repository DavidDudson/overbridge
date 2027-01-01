use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ob_fs::{read_json, write_atomic};
use ob_proto::state::State;
use ob_watch::{MainCheck, MainRead, renamed, without_checks};
use serde_json::{Value, json};

const EVERY_MS: u64 = 300_000;

fn file(meta: &Path) -> PathBuf {
    meta.join("main-ci.json")
}

fn github(slugs: &BTreeMap<String, Option<String>>) -> Vec<(String, String)> {
    slugs
        .iter()
        .filter_map(|(repo, slug)| Some((repo.clone(), slug.clone()?)))
        .collect()
}

fn claimed(state: &State) -> BTreeSet<&str> {
    state
        .workspaces
        .values()
        .flat_map(|work| work.repos.keys())
        .map(String::as_str)
        .collect()
}

/// `repos` are the claimed repos, `others` the rest.
fn stored_rows(stored: Option<&Value>) -> impl Iterator<Item = &Value> {
    ["repos", "others"]
        .into_iter()
        .filter_map(move |key| stored?.get(key)?.as_array())
        .flatten()
}

fn row_of<'stored>(stored: Option<&'stored Value>, repo: &str) -> Option<&'stored Value> {
    stored_rows(stored).find(|row| row.get("repo").and_then(Value::as_str) == Some(repo))
}

/// When `repo`'s main went red: kept while it stays red or reruns, dropped once it passes.
fn red_since(kept: Option<&Value>, state: &str, now: u64) -> Option<u64> {
    let kept = kept.and_then(|row| row.get("since")?.as_u64());

    match state {
        "failing" => kept.or(Some(now)),
        "running" => kept,
        _ => None,
    }
}

fn with_needs(read: &MainRead, needs: Vec<Vec<String>>) -> MainRead {
    let mut needs = needs.into_iter();
    let checks = read
        .checks
        .iter()
        .map(|check| MainCheck {
            needs: needs.next().unwrap_or_default(),
            ..check.clone()
        })
        .collect();

    MainRead {
        checks,
        ..read.clone()
    }
}

pub(crate) fn refresh(
    meta: &Path,
    now: u64,
    state: &State,
    slugs: &BTreeMap<String, Option<String>>,
    (mut run, edges): (
        impl FnMut(&str) -> String,
        impl Fn(&str, &MainRead) -> Vec<Vec<String>>,
    ),
) -> Option<bool> {
    let path = file(meta);
    let stored = read_json::<Value>(&path).ok().flatten();
    let number = |key: &str| stored.as_ref()?.get(key)?.as_u64();
    let age = number("tried").map(|tried| now.saturating_sub(tried));

    if age.is_some_and(|age| age < EVERY_MS) {
        return None;
    }

    let repos = github(slugs);
    let wanted: Vec<String> = repos.iter().map(|(_, slug)| slug.clone()).collect();
    let held = claimed(state);
    let mut reply = String::new();
    let found = (crate::providers::CI.main_status)(crate::providers::BOTS, &wanted, &mut |query| {
        reply = run(query);
        reply.clone()
    });
    let read = found.is_some();
    let bare = if read {
        let bare = without_checks(&reply, &wanted);

        json!(
            repos
                .iter()
                .filter(|(_, slug)| bare.contains(slug.as_str()))
                .map(|(repo, _)| repo)
                .collect::<Vec<_>>()
        )
    } else {
        stored
            .as_ref()
            .and_then(|stored| stored.get("bare"))
            .cloned()
            .unwrap_or_else(|| json!([]))
    };
    // by repo name, the slug GitHub redirects its registered one to
    let moved = if read {
        let renamed = renamed(&reply, &wanted);

        json!(
            repos
                .iter()
                .filter_map(|(repo, slug)| Some((repo.clone(), renamed.get(slug)?.clone())))
                .collect::<BTreeMap<_, _>>()
        )
    } else {
        stored
            .as_ref()
            .and_then(|stored| stored.get("moved"))
            .cloned()
            .unwrap_or_else(|| json!({}))
    };
    let (at, rows) = found.map_or_else(
        || {
            let kept = stored_rows(stored.as_ref())
                .cloned()
                .collect::<Vec<Value>>();

            (number("at").unwrap_or(0), kept)
        },
        |found| {
            let rows = repos
                .iter()
                .filter_map(|(repo, slug)| {
                    let kept = row_of(stored.as_ref(), repo);
                    // a head with no checks yet says nothing, so a red main stays as it was
                    let Some(read) = found.get(slug) else {
                        return kept.filter(|row| row.get("since").is_some()).cloned();
                    };
                    let mut row = serde_json::to_value(with_needs(read, edges(slug, read))).ok()?;
                    let state = row.get("state").and_then(Value::as_str).unwrap_or_default();
                    let since = red_since(kept, state, now);
                    let object = row.as_object_mut()?;

                    object.insert("repo".to_owned(), json!(repo));
                    object.insert("slug".to_owned(), json!(slug));

                    if let Some(since) = since {
                        object.insert("since".to_owned(), json!(since));
                    }

                    Some(row)
                })
                .collect::<Vec<Value>>();

            (now, rows)
        },
    );
    let (shown, others): (Vec<Value>, Vec<Value>) = rows.into_iter().partition(|row| {
        row.get("repo")
            .and_then(Value::as_str)
            .is_some_and(|repo| held.contains(repo))
    });
    let body = json!({ "at": at, "tried": now, "repos": shown, "others": others, "bare": bare, "moved": moved })
        .to_string();

    if let Err(err) = write_atomic(&path, body.as_bytes()) {
        tracing::warn!("watch: could not write {}: {err}", path.display());
    }
    Some(read)
}

#[cfg(test)]
#[path = "main_ci_tests.rs"]
mod tests;
