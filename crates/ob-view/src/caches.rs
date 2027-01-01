//! A missing or misshapen file reads as empty; the top cache is checked whole, the worklist and PR list drop bad rows.

use ob_proto::state_view::{self, StateError, Workspaces};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use ob_proto::gui::{LevelMapping, WorkRow, Worklist};
use ob_worklist::Wait;
use serde::Deserialize as _;
use serde_json::Value;

use crate::held::Listed;
use crate::sidebar::CheckIn;
use crate::top::{Cache, Input as TopInput};
use crate::{Ordered, Silence, prs, reading, worklist};

fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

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

pub(crate) fn top(held: Option<&Value>, ws: &str) -> TopInput {
    let cache = held
        .and_then(|raw| Cache::deserialize(raw).ok())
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

/// Bad rows and non-text notes are dropped.
pub(crate) fn worklist(held: Option<&Value>) -> worklist::Input {
    let raw = held.cloned();
    let waits = raw
        .as_ref()
        .and_then(|raw| raw.get("waits")?.as_array())
        .map_or_else(Vec::new, |waits| {
            waits
                .iter()
                .filter_map(|wait| Wait::deserialize(wait).ok())
                .collect()
        });
    let cache = raw
        .filter(|raw| {
            raw.get("rows").is_some_and(Value::is_array)
                && raw.get("notes").is_some_and(Value::is_array)
        })
        .map_or_else(
            || Worklist {
                at: 0,
                rows: Vec::new(),
                columns: Vec::new(),
                viewers: Vec::new(),
                scope: None,
                notes: Vec::new(),
                levels: LevelMapping::default(),
            },
            |raw| Worklist {
                at: raw.get("at").and_then(Value::as_u64).unwrap_or(0),
                rows: rows_of::<WorkRow>(&raw),
                columns: Vec::new(),
                viewers: strings_of(&raw, "viewers"),
                scope: raw
                    .get("scope")
                    .and_then(|scope| serde_json::from_value(scope.clone()).ok()),
                notes: strings_of(&raw, "notes"),
                levels: raw
                    .get("levels")
                    .and_then(|levels| serde_json::from_value(levels.clone()).ok())
                    .unwrap_or_default(),
            },
        );

    worklist::Input {
        cache,
        facts: worklist::Facts::default(),
        waits,
    }
}

fn strings_of(raw: &Value, key: &str) -> Vec<String> {
    raw.get(key)
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_owned))
                .collect()
        })
}

/// The review list's row, with the time the list was read.
pub(crate) fn review_row(held: Option<&Value>, slug: &str, pr: u64) -> Option<Listed> {
    let raw = held?;
    let row = raw.get("rows")?.as_array()?.iter().find(|row| {
        row.get("number").and_then(Value::as_u64) == Some(pr)
            && row
                .get("repo")
                .and_then(Value::as_str)
                .is_some_and(|repo| repo.eq_ignore_ascii_case(slug))
    })?;
    let mut listed: Listed = serde_json::from_value(row.clone()).ok()?;
    // A failed refresh keeps old rows but moves `at`, so it says nothing about when they were read.
    let failed = raw.get("error").is_some_and(|error| !error.is_null());
    listed.at = raw
        .get("at")
        .and_then(Value::as_u64)
        .filter(|_| !failed)
        .unwrap_or(0);

    Some(listed)
}

/// The checks of your PR list, each under the name its repo is registered by; none when the list does not read.
pub(crate) fn sidebar_checks(meta: &Path, held: Option<&Value>) -> Vec<CheckIn> {
    let mut checks = held.map_or_else(Vec::new, rows_of::<CheckIn>);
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

pub(crate) fn prs(meta: &Path, kind: &str, held: Option<&Value>) -> Result<prs::Input, StateError> {
    Ok(prs::Input {
        kind: kind.to_owned(),
        at: held
            .and_then(|value| value.get("at")?.as_u64())
            .unwrap_or(0),
        rows: held.map_or_else(Vec::new, rows_of::<prs::Row>),
        silence: silence(meta),
        envs: if kind == "reviews" {
            review_envs(meta)?
        } else {
            Vec::new()
        },
        review_env: None,
    })
}

/// An unreadable file silences nothing.
fn silence(meta: &Path) -> Silence {
    let read = |name: &str| read_json(&meta.join(name)).unwrap_or_default();

    Silence::new(read("silenced.json"), read("mentions.json"))
}

/// A review record that does not parse is dropped.
fn review_envs(meta: &Path) -> Result<Vec<prs::Env>, StateError> {
    let Some(state) = state_view::read(fs::read_to_string(meta.join("state.json")))? else {
        return Ok(Vec::new());
    };
    let records = Workspaces::of(&state)?
        .all()
        .collect::<Result<Vec<_>, _>>()?;

    Ok(records
        .into_iter()
        .filter_map(|workspace| {
            let ws = workspace.name();
            let mut record = workspace.fields().get("review")?.as_object()?.clone();

            record.insert("ws".to_owned(), Value::String(ws.to_owned()));
            record.remove("held");

            let mut env: prs::Env = serde_json::from_value(Value::Object(record)).ok()?;

            env.held = read_json(&meta.join("review-held").join(format!("{ws}.json")))
                .and_then(|raw| serde_json::from_value(raw).ok());
            env.progress = reading::progress(meta, ws);
            Some(env)
        })
        .collect())
}
