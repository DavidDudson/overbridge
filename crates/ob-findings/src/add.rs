//! `findings add`: a finding the ingest could not see.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::failure::Failure;
use crate::ids::bot_id;
use crate::js;
use crate::proof;
use crate::record::{Finding, commit_sha};
use crate::store::Store;
use crate::summary::summary_of;

pub(crate) const EXAMPLE: &str = r#"{"source":"coderabbit","reviewer":"coderabbitai[bot]","file":"src/a.ts","line":12,"severity":"nit","summary":"one line","recommendation":"the full text"}"#;

const SHAPE: &str = r#"expected an object like {"source":"coderabbit","reviewer":"coderabbitai[bot]","file":"src/a.ts","line":12,"severity":"nit","summary":"...","recommendation":"..."}"#;

const SOURCES: [&str; 6] = [
    "panel",
    "coderabbit-cli",
    "coderabbit",
    "copilot",
    "other-bot",
    "human",
];

const SEVERITIES: [&str; 4] = ["change-requested", "nit", "future", "unrated"];

fn pick(options: &[&'static str], value: Option<&Value>) -> Option<&'static str> {
    let wanted = value.and_then(Value::as_str)?;

    options.iter().copied().find(|option| *option == wanted)
}

fn cut<'obj>(object: &'obj Map<String, Value>, key: &str, max: usize) -> &'obj str {
    js::utf16_prefix(
        object.get(key).and_then(Value::as_str).unwrap_or_default(),
        max,
    )
}

fn number(object: &Map<String, Value>, key: &str) -> Option<u64> {
    object
        .get(key)
        .and_then(Value::as_u64)
        .filter(|number| *number > 0)
}

fn whole_text(object: &Map<String, Value>, key: &str) -> Option<String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn finding_from(raw: &Value, ws: &str, now: u64) -> Result<Finding, Failure> {
    let Some(object) = raw.as_object() else {
        return Err(Failure(format!(
            "{SHAPE}, got {}",
            js::stringify(Some(raw))
        )));
    };
    let Some(source) = pick(&SOURCES, object.get("source")) else {
        return Err(Failure(format!(
            "source must be one of {}, got {}",
            SOURCES.join(", "),
            js::stringify(object.get("source"))
        )));
    };
    let recommendation = js::trim(cut(object, "recommendation", 20_000));

    if recommendation.is_empty() {
        return Err(Failure(
            "recommendation is the reviewer's full text and is required".to_owned(),
        ));
    }
    let file = cut(object, "file", 400);
    let line = number(object, "line").unwrap_or_default();
    let severity = pick(&SEVERITIES, object.get("severity")).unwrap_or("unrated");
    let named = cut(object, "reviewer", 80);
    let reviewer = if named.is_empty() { source } else { named };
    let given = cut(object, "id", 80);
    let id = if given.is_empty() {
        bot_id(source, reviewer, file, &line.to_string(), recommendation)
    } else {
        given.to_owned()
    };
    let said = js::one_line(cut(object, "summary", 300));
    let sha = whole_text(object, "sha");

    if sha
        .as_deref()
        .is_some_and(|given| commit_sha(given).is_none())
    {
        return Err(Failure(format!(
            "sha is the commit the finding was found in (7 to 40 hex digits), got {}",
            js::stringify(object.get("sha"))
        )));
    }

    Ok(Finding {
        kind: "finding",
        id,
        at: now,
        ws: ws.to_owned(),
        source,
        reviewer: reviewer.to_owned(),
        file: file.to_owned(),
        line,
        severity,
        category: cut(object, "category", 60).to_owned(),
        summary: if said.is_empty() {
            summary_of(recommendation)
        } else {
            said
        },
        recommendation: recommendation.to_owned(),
        pr: number(object, "pr"),
        repo: whole_text(object, "repo"),
        thread: whole_text(object, "thread"),
        dedupe_key: whole_text(object, "dedupeKey")
            .map(|key| js::utf16_prefix(&key, 80).to_owned()),
        sha: sha.as_deref().and_then(commit_sha),
        bug: object.get("bug").and_then(Value::as_bool),
        proof: whole_text(object, "proof").and_then(|given| proof::stored(&given)),
    })
}

#[derive(Serialize)]
struct Recorded<'ids> {
    recorded: usize,
    ids: &'ids [String],
}

/// All items or none.
pub(crate) fn add(items: &[Value], ws: &str, now: u64, store: &Store) -> Result<String, Failure> {
    let mut found: Vec<Finding> = Vec::new();
    let mut problems: Vec<String> = Vec::new();

    for raw in items {
        match finding_from(raw, ws, now) {
            Ok(finding) => found.push(finding),
            Err(Failure(error)) => problems.push(error),
        }
    }

    if !problems.is_empty() {
        return Err(Failure(problems.join("\n")));
    }
    let ids: Vec<String> = found.iter().map(|finding| finding.id.clone()).collect();
    let recorded = found.len();

    store.append_findings(ws, found)?;

    serde_json::to_string(&Recorded {
        recorded,
        ids: &ids,
    })
    .map_err(|err| Failure(err.to_string()))
}
