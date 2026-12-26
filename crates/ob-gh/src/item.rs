//! One issue or PR as the bulk read reports it, and the one-line renderings of it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Newest comments an issue read keeps; the cache holds them, so a hit must stay cheap.
pub(crate) const COMMENTS_KEPT: usize = 30;

/// Issue or PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    /// An issue.
    Issue,
    /// A pull request.
    Pr,
}

impl ItemKind {
    /// The word used in lines and JSON.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Issue => "issue",
            Self::Pr => "pr",
        }
    }
}

/// A comment kept on an issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemComment {
    /// Login, when the author still exists.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub author: Option<String>,
    /// When it was written.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub at: Option<String>,
    /// The text, cut at 8000 characters.
    pub body: String,
}

/// A PR that closes an issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedBy {
    /// PR number.
    pub number: u64,
    /// Its state.
    pub state: String,
}

/// An issue another one points at: its parent, a sub-issue or a blocker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemRef {
    /// Issue number.
    pub number: u64,
    /// `owner/name`.
    pub repo: String,
    /// `OPEN` or `CLOSED`.
    pub state: String,
    /// Title.
    pub title: String,
}

/// One issue or PR. Optional fields are absent when the kind has none or a seeded entry never held them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GhItem {
    /// Issue or PR number.
    pub number: u64,
    /// Issue or PR.
    pub kind: ItemKind,
    /// `owner/name`.
    pub repo: String,
    /// Title.
    pub title: String,
    /// `OPEN`, `CLOSED` or (PRs) `MERGED`.
    pub state: String,
    /// Web address.
    pub url: String,
    /// Label names.
    pub labels: Vec<String>,
    /// Author login.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub author: Option<String>,
    /// Last update.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub updated_at: Option<String>,
    /// When closed.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub closed_at: Option<String>,
    /// When merged.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub merged_at: Option<String>,
    /// Body, cut at 20000 characters.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub body: Option<String>,
    /// PR: draft.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub is_draft: Option<bool>,
    /// PR: head branch.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub head: Option<String>,
    /// PR: base branch.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub base: Option<String>,
    /// PR: head commit.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub head_sha: Option<String>,
    /// PR: `MERGEABLE`, `CONFLICTING` or `UNKNOWN`.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub mergeable: Option<String>,
    /// PR: GitHub's merge state.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub merge_state_status: Option<String>,
    /// PR: review decision.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub review_decision: Option<String>,
    /// PR: the head commit's check rollup, or `NONE`.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub checks: Option<String>,
    /// PR: unresolved review threads.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub unresolved: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub review_comments: Option<u64>,
    /// PR: issues it closes.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub closes: Option<Vec<u64>>,
    /// Issue: PRs that close it.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub closed_by: Option<Vec<ClosedBy>>,
    /// Issue: its parent issue.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub parent: Option<ItemRef>,
    /// Issue: its sub-issues.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sub_issues: Option<Vec<ItemRef>>,
    /// Issue: the issues that block it.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub blocked_by: Option<Vec<ItemRef>>,
    /// Issue: the newest comments, oldest first.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub comments: Option<Vec<ItemComment>>,
    /// Issue: how many comments it has.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub comment_count: Option<u64>,
    /// Issue: assigned logins.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub assignees: Option<Vec<String>>,
    /// Issue: milestone title.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub milestone: Option<String>,
    /// Whether this came from the full query; a seed from the claimed-PR batch is not.
    pub complete: bool,
}

impl GhItem {
    /// An item is immutable once it is done: a merged PR, a closed issue or PR.
    #[must_use]
    pub fn is_immutable(&self) -> bool {
        self.state == "MERGED" || self.state == "CLOSED"
    }

    /// Whether this item can answer a read; `beyond_seeded` is a read that wants the body or the links, which a seeded entry lacks along with the branch names.
    #[must_use]
    pub const fn answers(&self, beyond_seeded: bool) -> bool {
        self.complete || !beyond_seeded
    }

    /// The item as a JSON object, in field order.
    #[must_use]
    pub fn to_object(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        }
    }
}

/// Fields a caller may pick with `--fields`; every item has the first group, PRs the second.
pub(crate) const ITEM_FIELDS: [&str; 19] = [
    "number",
    "kind",
    "repo",
    "title",
    "state",
    "url",
    "labels",
    "author",
    "updatedAt",
    "closedAt",
    "mergedAt",
    "body",
    "comments",
    "commentCount",
    "assignees",
    "milestone",
    "parent",
    "subIssues",
    "blockedBy",
];
/// PR-only fields.
pub(crate) const PR_ONLY_FIELDS: [&str; 10] = [
    "isDraft",
    "head",
    "base",
    "headSha",
    "mergeable",
    "mergeStateStatus",
    "reviewDecision",
    "checks",
    "unresolved",
    "closes",
];
/// Fields `pr-state` shows by default.
pub(crate) const STATE_FIELDS: [&str; 13] = [
    "number",
    "kind",
    "title",
    "state",
    "url",
    "isDraft",
    "head",
    "headSha",
    "mergeable",
    "mergeStateStatus",
    "reviewDecision",
    "checks",
    "unresolved",
];
/// Fields shown by default.
pub(crate) const DEFAULT_FIELDS: [&str; 7] = [
    "number", "kind", "title", "state", "url", "labels", "closedAt",
];

/// The named fields of `item`, skipping those it lacks, in the order asked.
#[must_use]
pub(crate) fn pick(item: &GhItem, fields: &[String]) -> Map<String, Value> {
    let all = item.to_object();
    let mut out = Map::new();
    for field in fields {
        if let Some(value) = all.get(field) {
            out.insert(field.clone(), value.clone());
        }
    }
    out
}

/// `2m`, `3h`, `4d`: an age for a line.
#[must_use]
pub fn age_text(ms: u64) -> String {
    let secs = ms.saturating_add(500) / 1000;
    if secs < 90 {
        return format!("{secs}s");
    }
    if secs < 5400 {
        return format!("{}m", secs.saturating_add(30) / 60);
    }
    if secs < 172_800 {
        format!("{}h", secs.saturating_add(1800) / 3600)
    } else {
        format!("{}d", secs.saturating_add(43_200) / 86_400)
    }
}

/// One line per item: `#12 issue CLOSED 2026-01-02 "title" [a,b] url`, a PR with its live state.
#[must_use]
pub(crate) fn item_line(item: &GhItem, live_state: bool) -> String {
    use std::fmt::Write as _;
    let mut line = format!("#{} {} {}", item.number, item.kind.word(), item.state);
    if item.is_draft == Some(true) {
        line.push_str(" draft");
    }
    if let Some(closed) = item.closed_at.as_deref().filter(|day| !day.is_empty()) {
        line.push(' ');
        line.extend(closed.chars().take(10));
    }
    write!(line, " \"{}\"", item.title).unwrap_or_default();
    if !item.labels.is_empty() {
        write!(line, " [{}]", item.labels.join(",")).unwrap_or_default();
    }
    if item.kind == ItemKind::Pr && (live_state || item.state == "OPEN") {
        let or_unknown = |value: &Option<String>| value.clone().unwrap_or_else(|| "?".into());
        write!(
            line,
            " checks:{} merge:{}/{} review:{} threads:{}",
            or_unknown(&item.checks),
            or_unknown(&item.mergeable),
            or_unknown(&item.merge_state_status),
            item.review_decision.as_deref().unwrap_or("NONE"),
            item.unresolved
                .map_or_else(|| "?".into(), |count| count.to_string()),
        )
        .unwrap_or_default();
    }
    write!(line, " {}", item.url).unwrap_or_default();
    line
}

/// `linked` lines: what closes what.
#[must_use]
pub(crate) fn linked_lines(items: &[Option<&GhItem>], asked: &[u64]) -> Vec<String> {
    items
        .iter()
        .zip(asked)
        .map(|(item, asked_number)| {
            let Some(item) = item else {
                return format!("#{asked_number} not found");
            };
            if item.kind == ItemKind::Pr {
                let closes = match item.closes.as_deref() {
                    Some(list) if !list.is_empty() => list
                        .iter()
                        .map(|number| format!("#{number}"))
                        .collect::<Vec<_>>()
                        .join(" "),
                    _ => "nothing".into(),
                };
                return format!("#{} pr closes {closes}", item.number);
            }
            let by = match item.closed_by.as_deref() {
                Some(list) if !list.is_empty() => list
                    .iter()
                    .map(|pull| format!("#{} {}", pull.number, pull.state))
                    .collect::<Vec<_>>()
                    .join(", "),
                _ => "no PR".into(),
            };
            format!("#{} issue closed by {by}", item.number)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(0, "0s")]
    #[case(89_000, "89s")]
    #[case(89_600, "2m")]
    #[case(90_000, "2m")]
    #[case(5_399_000, "90m")]
    #[case(5_400_000, "2h")]
    #[case(172_799_000, "48h")]
    #[case(172_800_000, "2d")]
    fn ages(#[case] ms: u64, #[case] text: &str) {
        assert_eq!(age_text(ms), text);
    }
}
