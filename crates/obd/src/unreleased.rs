//! What each repo with a `release:` block has merged and not released, read for the Repos screen.
//!
//! One GraphQL query at most once per 5 minutes, into `<meta>/unreleased.json`. A repo the read could not judge is
//! stored without `pending`, which the view shows as not known.

use std::collections::BTreeMap;
use std::path::Path;

use ob_config::{RootLayers, item_id_of, layers_for, load_section, parse_yaml, resolve_config};
use ob_fs::{read_json, write_atomic};
use ob_release::ReleaseSection;
use ob_release::read::{Merge, parse, query_part};
use serde_json::{Value, json};

const EVERY_MS: u64 = 300_000;

/// A repo to read: its name, GitHub slug, owner as `repos.toml` names it and `release:` block.
struct Wanted {
    repo: String,
    slug: String,
    owner: String,
    release: ReleaseSection,
}

fn resolved(layers: &RootLayers, repo: &str, owner: &str, file: Option<&str>) -> Option<Value> {
    let parsed = file.and_then(|text| parse_yaml(text, "overbridge.yml").ok());
    let read = |parsed: Option<&Value>| {
        resolve_config(parsed, Some(repo), "overbridge.yml", layers, Some(owner)).ok()
    };

    // a repo file that does not load leaves the root config's answer
    read(parsed.as_ref()).or_else(|| read(None))
}

fn wanted(root: &Path, slugs: &BTreeMap<String, Option<String>>) -> Vec<Wanted> {
    let Some(config) = ob_config::read_root_text(&root.join("config.yml"))
        .ok()
        .and_then(|text| parse_yaml(&text, "config.yml").ok())
    else {
        return Vec::new();
    };

    slugs
        .iter()
        .filter_map(|(repo, slug)| {
            let slug = slug.clone()?;
            let owner = slug.split('/').next()?.to_owned();
            let layers = layers_for(Some(&config), Some(&owner.to_lowercase()), Some(repo), None);
            let release: ReleaseSection = load_section(&layers).ok()?;

            release.start.is_some().then(|| Wanted {
                repo: repo.clone(),
                slug,
                owner,
                release,
            })
        })
        .collect()
}

fn query(wanted: &[Wanted]) -> String {
    let parts: Vec<String> = wanted
        .iter()
        .enumerate()
        .filter_map(|(index, repo)| {
            let (owner, name) = repo.slug.split_once('/')?;

            Some(query_part(&format!("r{index}"), owner, name, &repo.release))
        })
        .collect();

    format!(
        "query {{ rateLimit {{ cost remaining resetAt }} {} }}",
        parts.join(" ")
    )
}

fn ticket(pm: Option<&Value>, merge: &Merge) -> Option<String> {
    let named = item_id_of(pm, Some(&merge.branch));

    Some(named)
        .filter(|id| !id.is_empty())
        .or_else(|| merge.closes.map(|issue| issue.to_string()))
}

fn rows_of(pm: Option<&Value>, merges: &[Merge]) -> Vec<Value> {
    merges
        .iter()
        .map(|merge| {
            json!({
                "pr": merge.pr, "title": merge.title, "url": merge.url, "by": merge.by, "at": merge.at,
                "ticket": ticket(pm, merge), "afterSteps": merge.after_steps,
            })
        })
        .collect()
}

fn row(layers: &RootLayers, wanted: &Wanted, reply: &Value) -> Value {
    let stale_after_ms = u64::from(wanted.release.stale_after.millis());
    let Some(read) = parse(reply, &wanted.release) else {
        return json!({"repo": wanted.repo, "staleAfterMs": stale_after_ms});
    };
    let file = reply.pointer("/file/text").and_then(Value::as_str);
    let config = resolved(layers, &wanted.repo, &wanted.owner, file);
    let pm = config
        .as_ref()
        .and_then(|config| config.get("projectManagement"));

    json!({
        "repo": wanted.repo, "staleAfterMs": stale_after_ms, "latest": read.latest, "more": read.more,
        "pending": rows_of(pm, &read.pending), "last": rows_of(pm, &read.last),
        "steps": read.steps,
    })
}

/// `Some(false)` when GitHub did not answer, `Some(true)` when the file was otherwise written; `None` when not.
pub(crate) fn refresh(
    root: &Path,
    meta: &Path,
    now: u64,
    slugs: &BTreeMap<String, Option<String>>,
    run: impl FnOnce(&str) -> String,
) -> Option<bool> {
    let path = meta.join("unreleased.json");
    let tried = read_json::<Value>(&path)
        .ok()
        .flatten()
        .and_then(|stored| stored.get("at")?.as_u64());

    if tried.is_some_and(|tried| now.saturating_sub(tried) < EVERY_MS) {
        return None;
    }

    let wanted = wanted(root, slugs);

    if wanted.is_empty() {
        // nothing is configured, so no earlier row may stay
        return path.exists().then(|| {
            write_atomic(
                &path,
                json!({"at": now, "repos": []}).to_string().as_bytes(),
            )
            .is_ok()
        });
    }

    let layers = crate::view_apps::root_layers(root).ok()?;
    let reply: Value = serde_json::from_str(&run(&query(&wanted))).unwrap_or(Value::Null);
    let rows: Vec<Value> = wanted
        .iter()
        .enumerate()
        .map(|(index, repo)| {
            row(
                &layers,
                repo,
                reply
                    .pointer(&format!("/data/r{index}"))
                    .unwrap_or(&Value::Null),
            )
        })
        .collect();
    let answered = reply.get("data").is_some_and(Value::is_object);

    write_atomic(
        &path,
        json!({"at": now, "repos": rows}).to_string().as_bytes(),
    )
    .is_ok()
    .then_some(answered)
}

#[cfg(test)]
#[path = "unreleased_tests.rs"]
mod tests;
