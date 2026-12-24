//! The cache files behind `GET /view/top/<ws>`, `/view/worklist` and `/view/prs/<kind>`, read into the inputs of the builders
//! (`readTopCache`, `readWorklist` and `readPrList` of the TypeScript side).
//!
//! A file that is missing, unreadable or misshapen reads as the empty cache, as it does there. The top cache is checked as a
//! whole by its types; the worklist and the PR list keep the rows that read and drop the others.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use ob_proto::gui::{WorkRow, Worklist};
use serde_json::Value;

use crate::held::Listed;
use crate::sidebar::CheckIn;
use crate::top::{Cache, Input as TopInput};
use crate::{Ordered, Silence, prs, worklist};

fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

/// The rows of `value` that read as `Row`.
fn rows_of<Row: serde::de::DeserializeOwned>(value: &Value) -> Vec<Row> {
    value
        .get("rows")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |rows| {
            rows.iter()
                .filter_map(|row| serde_json::from_value(row.clone()).ok())
                .collect()
        })
}

/// `<meta>/top/<ws>.json`; the empty cache when it does not read.
pub(crate) fn top(meta: &Path, ws: &str) -> TopInput {
    let cache = read_json(&meta.join("top").join(format!("{ws}.json")))
        .and_then(|raw| serde_json::from_value::<Cache>(raw).ok())
        .unwrap_or_else(|| Cache {
            at: 0,
            headline: None,
            title: None,
            priority: None,
            priority_icon: None,
            links: Vec::new(),
            buttons: Ordered::default(),
            message: None,
            merged: BTreeMap::new(),
        });

    TopInput {
        ws: ws.to_owned(),
        cache,
        state: None,
    }
}

/// `<meta>/worklist.json`; no rows when it does not read. A row that does not read is dropped, and so is a note that is not text.
pub(crate) fn worklist(meta: &Path) -> worklist::Input {
    let cache = read_json(&meta.join("worklist.json"))
        .filter(|raw| {
            raw.get("rows").is_some_and(Value::is_array)
                && raw.get("notes").is_some_and(Value::is_array)
        })
        .map_or_else(
            || Worklist {
                at: 0,
                rows: Vec::new(),
                notes: Vec::new(),
            },
            |raw| Worklist {
                at: raw.get("at").and_then(Value::as_u64).unwrap_or(0),
                rows: rows_of::<WorkRow>(&raw),
                notes: raw
                    .get("notes")
                    .and_then(Value::as_array)
                    .map_or_else(Vec::new, |notes| {
                        notes
                            .iter()
                            .filter_map(|note| note.as_str().map(str::to_owned))
                            .collect()
                    }),
            },
        );

    worklist::Input {
        cache,
        facts: worklist::Facts::default(),
    }
}

/// The row of `slug#pr` in `<meta>/prlist-reviews.json`, with the time the list was read.
pub(crate) fn review_row(meta: &Path, slug: &str, pr: u64) -> Option<Listed> {
    let raw = read_json(&meta.join("prlist-reviews.json"))?;
    let row = raw.get("rows")?.as_array()?.iter().find(|row| {
        row.get("number").and_then(Value::as_u64) == Some(pr)
            && row
                .get("repo")
                .and_then(Value::as_str)
                .is_some_and(|repo| repo.eq_ignore_ascii_case(slug))
    })?;
    let mut listed: Listed = serde_json::from_value(row.clone()).ok()?;
    // a failed refresh keeps the old rows but moves `at`, so it says nothing about when they were read
    let failed = raw.get("error").is_some_and(|error| !error.is_null());
    listed.at = raw
        .get("at")
        .and_then(Value::as_u64)
        .filter(|_| !failed)
        .unwrap_or(0);

    Some(listed)
}

/// The checks of your PR list, each under the name its repo is registered by; none when the list does not read.
pub(crate) fn sidebar_checks(meta: &Path) -> Vec<CheckIn> {
    let mut checks = read_json(&meta.join("prlist-prs.json"))
        .as_ref()
        .map_or_else(Vec::new, rows_of::<CheckIn>);
    // the list names a repo as `owner/name`, a claim by its registered name
    let registry = meta.parent().map_or_default(ob_config::registry);

    for check in &mut checks {
        if let Some((name, _)) = registry
            .iter()
            .find(|(_, slug)| slug.eq_ignore_ascii_case(&check.repo))
        {
            check.repo.clone_from(name);
        }
    }

    checks
}

/// `<meta>/prlist-<kind>.json`; no rows when it does not read.
pub(crate) fn prs(meta: &Path, kind: &str) -> prs::Input {
    let raw = read_json(&meta.join(format!("prlist-{kind}.json")));

    prs::Input {
        kind: kind.to_owned(),
        at: raw
            .as_ref()
            .and_then(|value| value.get("at")?.as_u64())
            .unwrap_or(0),
        rows: raw.as_ref().map_or_else(Vec::new, rows_of::<prs::Row>),
        silence: silence(meta),
        envs: if kind == "reviews" {
            review_envs(meta)
        } else {
            Vec::new()
        },
    }
}

/// `silenced.json` and `mentions.json`; a file that does not read silences nothing.
fn silence(meta: &Path) -> Silence {
    let read = |name: &str| read_json(&meta.join(name)).unwrap_or_default();

    Silence::new(read("silenced.json"), read("mentions.json"))
}

/// The review environments of `state.json`, each with what it holds; a record that does not read is dropped.
fn review_envs(meta: &Path) -> Vec<prs::Env> {
    let Some(state) = read_json(&meta.join("state.json")) else {
        return Vec::new();
    };
    let Some(workspaces) = state.get("workspaces").and_then(Value::as_object) else {
        return Vec::new();
    };

    workspaces
        .iter()
        .filter_map(|(ws, workspace)| {
            let mut record = workspace.get("review")?.as_object()?.clone();

            record.insert("ws".to_owned(), Value::String(ws.clone()));
            record.remove("held");

            let mut env: prs::Env = serde_json::from_value(Value::Object(record)).ok()?;

            env.held = read_json(&meta.join("review-held").join(format!("{ws}.json")))
                .and_then(|raw| serde_json::from_value(raw).ok());
            Some(env)
        })
        .collect()
}
