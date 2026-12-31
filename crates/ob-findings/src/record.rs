//! The kinds of line in a findings file; the key order is part of the format.

use serde::Serialize;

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
    /// The commit the finding was found in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sha: Option<String>,
    /// Whether the reviewer calls this a possible bug.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bug: Option<bool>,
    /// The steps or input that trigger it, and what the user sees.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) proof: Option<String>,
}

/// An abbreviated or full commit SHA.
pub(crate) fn commit_sha(text: &str) -> Option<String> {
    ((7..=40).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| text.to_ascii_lowercase())
}

/// Names the finding by id or thread id.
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
    /// The commit that fixed an actioned finding.
    #[serde(rename = "fixSha", skip_serializing_if = "Option::is_none")]
    pub(crate) fix_sha: Option<String>,
}

/// What the agent makes of a finding, named by id or thread id.
#[derive(Debug, Serialize)]
pub(crate) struct Triage {
    pub(crate) kind: &'static str,
    pub(crate) at: u64,
    pub(crate) ws: String,
    pub(crate) id: String,
    pub(crate) category: &'static str,
    pub(crate) recommend: &'static str,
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
