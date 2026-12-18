//! The three kinds of line in a findings file, with the key order `JSON.stringify` gave them in the TypeScript command.

use serde::Serialize;

/// One finding as stored: where it is and the reviewer's whole text.
#[derive(Debug, Serialize)]
pub(crate) struct Finding {
    pub(crate) kind: &'static str,
    pub(crate) id: String,
    pub(crate) at: u64,
    pub(crate) ws: String,
    pub(crate) source: &'static str,
    pub(crate) reviewer: String,
    pub(crate) file: String,
    pub(crate) line: u64,
    pub(crate) severity: &'static str,
    pub(crate) category: String,
    pub(crate) summary: String,
    pub(crate) recommendation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pr: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) thread: Option<String>,
    #[serde(rename = "dedupeKey", skip_serializing_if = "Option::is_none")]
    pub(crate) dedupe_key: Option<String>,
}

/// What became of a finding; it names it by id or by thread id.
#[derive(Debug, Serialize)]
pub(crate) struct Disposition {
    pub(crate) kind: &'static str,
    pub(crate) at: u64,
    pub(crate) ws: String,
    pub(crate) id: String,
    pub(crate) outcome: &'static str,
    pub(crate) note: String,
    pub(crate) by: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) fix: Option<&'static str>,
    #[serde(rename = "duplicateOf", skip_serializing_if = "Option::is_none")]
    pub(crate) duplicate_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<&'static str>,
}

/// The agent says these findings are one issue.
#[derive(Debug, Serialize)]
pub(crate) struct Link {
    pub(crate) kind: &'static str,
    pub(crate) at: u64,
    pub(crate) ws: String,
    pub(crate) ids: Vec<String>,
    pub(crate) key: String,
}
