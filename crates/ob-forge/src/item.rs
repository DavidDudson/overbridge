//! One issue or PR as a bulk read reports it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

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
pub struct ForgeItem {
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
    /// The newest comments, oldest first.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub comments: Option<Vec<ItemComment>>,
    /// How many comments it has.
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

impl ForgeItem {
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
