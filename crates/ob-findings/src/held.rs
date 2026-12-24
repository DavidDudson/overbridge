//! Review feedback held for the user to post (`<meta>/review-held/<ws>.json`), as `src/review-held.ts` reads and writes it.

#![expect(
    clippy::module_name_repetitions,
    reason = "`read_held` and its like stay readable at their call sites in other crates"
)]

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

/// How much a finding matters; the panel's three tiers.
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

    /// The tier as GitHub comments show it.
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

/// One held finding. `keep` is whether the review sends it; the user toggles it.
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

/// The findings prepared for one PR, and the head commit they were prepared for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub slug: String,
    pub pr: i64,
    pub head: String,
    pub at: String,
    pub summary: String,
    pub findings: Vec<Finding>,
}

/// What reading a held file found.
#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    Held(Held),
    /// Nothing, or a file that is not a held review.
    NotHeld,
    /// A shape this port does not read the way JavaScript does (a number that is not a whole one, JSON JavaScript parses and Rust does not).
    Declined,
}

/// What `toggled` changes.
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

/// A number field as JavaScript's `numberField(...) ?? 0`: 0 when it is not a number. None when it is a number that is not a whole one.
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

/// A held file's text: findings of an unknown tier are dropped, as the TypeScript parser drops them.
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

    Read::Held(Held {
        slug,
        pr,
        head: text(object, "head"),
        at: text(object, "at"),
        summary: text(object, "summary"),
        findings,
    })
}

/// The held feedback of `ws`; a file that cannot be read is no feedback.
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

/// The file's text: two-space JSON and a newline, as TypeScript writes it.
#[must_use]
pub fn held_text(held: &Held) -> Option<String> {
    let findings: Vec<Value> = held.findings.iter().map(finding_json).collect();
    let file = json!({
        "slug": held.slug,
        "pr": held.pr,
        "head": held.head,
        "at": held.at,
        "summary": held.summary,
        "findings": findings,
    });

    serde_json::to_string_pretty(&file)
        .ok()
        .map(|body| format!("{body}\n"))
}

/// Replace the held file, atomically and readable by the user only.
#[must_use]
pub fn write_held(meta: &Path, ws: &str, held: &Held) -> bool {
    let Some(body) = held_text(held) else {
        return false;
    };

    std::fs::create_dir_all(meta.join("review-held")).is_ok()
        && ob_fs::write_atomic_mode(&held_path(meta, ws), body.as_bytes(), 0o600).is_ok()
}

/// `held` with the findings in `which` flipped, or set to `keep` when it is given; `All` without `keep` keeps every finding unless all are kept already.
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

/// The findings the review sends.
#[must_use]
pub fn kept(held: &Held) -> usize {
    held.findings.iter().filter(|found| found.keep).count()
}
