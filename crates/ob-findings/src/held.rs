//! Review feedback held for the user to post (`<meta>/review-held/<ws>.json`).

#![expect(
    clippy::module_name_repetitions,
    reason = "`read_held` and its like stay readable at their call sites in other crates"
)]

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

/// The panel's three tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    ChangeRequested,
    Nit,
    Future,
}

impl Severity {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ChangeRequested => "change-requested",
            Self::Nit => "nit",
            Self::Future => "future",
        }
    }

    /// As GitHub comments show it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ChangeRequested => "Change requested",
            Self::Nit => "Nit",
            Self::Future => "Later",
        }
    }

    #[must_use]
    pub fn from_name(text: &str) -> Option<Self> {
        [Self::ChangeRequested, Self::Nit, Self::Future]
            .into_iter()
            .find(|severity| severity.name() == text)
    }
}

/// `keep`: the review sends it; the user toggles it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub id: i64,
    pub severity: Severity,
    pub persona: String,
    pub file: String,
    pub line: i64,
    pub summary: String,
    pub detail: String,
    pub suggestion: String,
    pub keep: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub check: String,
    pub result: String,
    pub ok: bool,
    pub command: Option<String>,
}

/// A key change of the PR, listed most important first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub file: String,
    /// First and last line on the new side.
    pub lines: Option<(u64, u64)>,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub slug: String,
    pub pr: i64,
    pub head: String,
    pub at: String,
    pub summary: String,
    pub does: String,
    pub checked: Vec<Check>,
    pub skim: String,
    pub changes: Vec<Change>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    Held(Box<Held>),
    /// Also a file that is not a held review.
    NotHeld,
    /// A shape that cannot be read the way JavaScript does (a non-whole number, JSON JavaScript parses and Rust does not).
    Declined,
}

#[derive(Debug)]
pub enum Which {
    All,
    Ids(Vec<i64>),
}

#[must_use]
pub fn held_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("review-held").join(format!("{ws}.json"))
}

fn text(object: &Map<String, Value>, key: &str) -> String {
    object
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// 0 when not a number; `None` for a non-whole number.
fn number(object: &Map<String, Value>, key: &str) -> Option<i64> {
    match object.get(key) {
        Some(Value::Number(found)) => found.as_i64(),
        _ => Some(0),
    }
}

fn finding(object: &Map<String, Value>, severity: Severity) -> Option<Finding> {
    Some(Finding {
        id: number(object, "id")?,
        severity,
        persona: text(object, "persona"),
        file: text(object, "file"),
        line: number(object, "line")?,
        summary: text(object, "summary"),
        detail: text(object, "detail"),
        suggestion: text(object, "suggestion"),
        keep: object.get("keep") == Some(&Value::Bool(true)),
    })
}

/// Findings of an unknown tier are dropped.
#[must_use]
pub fn parse_held(raw: &str) -> Read {
    let Ok(json) = serde_json::from_str::<Value>(raw) else {
        return Read::Declined;
    };
    let Some(object) = json.as_object() else {
        return Read::NotHeld;
    };
    let Some(items) = object.get("findings").and_then(Value::as_array) else {
        return Read::NotHeld;
    };
    let slug = text(object, "slug");
    let Some(pr) = number(object, "pr") else {
        return Read::Declined;
    };

    if slug.is_empty() || pr == 0 {
        return Read::NotHeld;
    }
    let mut findings = Vec::new();

    for item in items {
        let Some(entry) = item.as_object() else {
            continue;
        };
        let Some(severity) = Severity::from_name(&text(entry, "severity")) else {
            continue;
        };
        let Some(parsed) = finding(entry, severity) else {
            return Read::Declined;
        };

        findings.push(parsed);
    }

    Read::Held(Box::new(Held {
        slug,
        pr,
        head: text(object, "head"),
        at: text(object, "at"),
        summary: text(object, "summary"),
        does: text(object, "does"),
        checked: checks_of(object),
        skim: text(object, "skim"),
        changes: changes_of(object),
        findings,
    }))
}

#[must_use]
pub fn checks_of(object: &Map<String, Value>) -> Vec<Check> {
    object
        .get("checked")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|entry| Check {
            check: text(entry, "check"),
            result: text(entry, "result"),
            ok: entry.get("ok") == Some(&Value::Bool(true)),
            command: Some(text(entry, "command")).filter(|command| !command.is_empty()),
        })
        .filter(|found| !found.check.is_empty())
        .collect()
}

/// The `changes` of `object`, in order. One with no file or reason is dropped, a bad range only loses its lines.
#[must_use]
pub fn changes_of(object: &Map<String, Value>) -> Vec<Change> {
    let lines = |entry: &Map<String, Value>| {
        let [start, end] = entry.get("lines")?.as_array()?.as_slice() else {
            return None;
        };
        let pair = (start.as_u64()?, end.as_u64()?);

        (pair.0 > 0 && pair.0 <= pair.1).then_some(pair)
    };

    object
        .get("changes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|entry| Change {
            file: text(entry, "file"),
            lines: lines(entry),
            why: text(entry, "why"),
        })
        .filter(|found| !found.file.is_empty() && !found.why.is_empty())
        .collect()
}

fn change_json(change: &Change) -> Value {
    let mut entry = json!({ "file": change.file, "why": change.why });
    if let (Some((start, end)), Some(fields)) = (change.lines, entry.as_object_mut()) {
        fields.insert("lines".to_owned(), json!([start, end]));
    }

    entry
}

/// A file that cannot be read is no feedback.
#[must_use]
pub fn read_held(meta: &Path, ws: &str) -> Read {
    std::fs::read_to_string(held_path(meta, ws)).map_or(Read::NotHeld, |raw| parse_held(&raw))
}

fn finding_json(found: &Finding) -> Value {
    json!({
        "id": found.id,
        "severity": found.severity.name(),
        "persona": found.persona,
        "file": found.file,
        "line": found.line,
        "summary": found.summary,
        "detail": found.detail,
        "suggestion": found.suggestion,
        "keep": found.keep,
    })
}

/// Two-space JSON and a newline.
#[must_use]
pub fn held_text(held: &Held) -> Option<String> {
    let findings: Vec<Value> = held.findings.iter().map(finding_json).collect();
    let mut file = Map::new();
    file.insert("slug".to_owned(), json!(held.slug));
    file.insert("pr".to_owned(), json!(held.pr));
    file.insert("head".to_owned(), json!(held.head));
    file.insert("at".to_owned(), json!(held.at));
    file.insert("summary".to_owned(), json!(held.summary));
    if !held.does.is_empty() {
        file.insert("does".to_owned(), json!(held.does));
    }
    if !held.checked.is_empty() {
        let checked: Vec<Value> = held
            .checked
            .iter()
            .map(|one| {
                let mut entry = json!({ "check": one.check, "result": one.result, "ok": one.ok });
                if let (Some(command), Some(fields)) = (&one.command, entry.as_object_mut()) {
                    fields.insert("command".to_owned(), json!(command));
                }
                entry
            })
            .collect();
        file.insert("checked".to_owned(), Value::Array(checked));
    }
    if !held.skim.is_empty() {
        file.insert("skim".to_owned(), json!(held.skim));
    }
    if !held.changes.is_empty() {
        let changes = held.changes.iter().map(change_json).collect();
        file.insert("changes".to_owned(), Value::Array(changes));
    }
    file.insert("findings".to_owned(), Value::Array(findings));

    serde_json::to_string_pretty(&file)
        .ok()
        .map(|body| format!("{body}\n"))
}

/// Atomic, readable by the user only.
#[must_use]
pub fn write_held(meta: &Path, ws: &str, held: &Held) -> bool {
    let Some(body) = held_text(held) else {
        return false;
    };

    std::fs::create_dir_all(meta.join("review-held")).is_ok()
        && ob_fs::write_atomic_mode(&held_path(meta, ws), body.as_bytes(), 0o600).is_ok()
}

/// Flips `which`, or sets it to `keep`; `All` without `keep` keeps every finding unless all are kept already.
#[must_use]
pub fn toggled(held: &Held, which: &Which, keep: Option<bool>) -> Held {
    let target = keep.unwrap_or_else(|| !held.findings.iter().all(|found| found.keep));
    let findings = held
        .findings
        .iter()
        .map(|found| {
            let mut next = found.clone();

            match which {
                Which::All => next.keep = target,
                Which::Ids(ids) if ids.contains(&found.id) => {
                    next.keep = keep.unwrap_or(!found.keep);
                }
                Which::Ids(_) => {}
            }

            next
        })
        .collect();

    Held {
        findings,
        ..held.clone()
    }
}

#[must_use]
pub fn kept(held: &Held) -> usize {
    held.findings.iter().filter(|found| found.keep).count()
}
