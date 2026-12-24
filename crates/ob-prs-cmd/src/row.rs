//! The PR row as the `@prs` list caches it.

use serde::Deserialize;

/// Set when the list is folded, never cached.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackMark {
    /// Bottom PR URL.
    pub key: String,
    /// 0 for the bottom PR.
    pub depth: usize,
    /// Place among the stack's layers, bottom first.
    pub position: usize,
    /// PRs in the stack.
    pub size: usize,
    pub expanded: bool,
    /// Last of its siblings, so its tree glyph closes the branch.
    pub last: bool,
    /// Set while folded; keys act on the bottom row, never the summary.
    #[serde(default)]
    pub layers: Option<Vec<PrRow>>,
}

/// An automated reviewer's state on a PR (Copilot, `CodeRabbit`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Bot {
    pub name: String,
    pub state: String,
    #[serde(default)]
    pub detail: Option<String>,
}

/// Preparation state and count of findings to send.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReviewEnv {
    pub status: String,
    pub kept: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PrRow {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    pub draft: bool,
    pub updated_at: String,
    /// `CONFLICTING` is a merge conflict.
    pub mergeable: Option<String>,
    /// GitHub's `mergeStateStatus`.
    pub merge_state: Option<String>,
    /// Unresolved, opened by people.
    pub human_threads: Option<u64>,
    /// Unresolved, opened by bots.
    pub bot_threads: Option<u64>,
    /// The PR's head commit, so an action applies only to the commit it was asked for.
    pub head: Option<String>,
    /// The PR's head branch.
    pub branch: Option<String>,
    /// Another PR's head branch when stacked.
    pub base: Option<String>,
    /// Head is in a fork, so no base-repo PR can sit on it.
    pub cross_repo: Option<bool>,
    /// Requested and not yet answered.
    pub review_requested: Option<bool>,
    /// In GitHub's merge queue.
    pub queued: Option<bool>,
    pub auto_merge: Option<bool>,
    /// A repo gate blocks the merge.
    pub gated: Option<bool>,
    /// Merged recently.
    pub merged: Option<bool>,
    pub ci: Option<String>,
    /// Failed check names on the head commit.
    pub failing: Option<Vec<String>>,
    /// GitHub's `reviewDecision`.
    pub decision: Option<String>,
    pub bots: Option<Vec<Bot>>,
    /// Reviews list: asked of me or of my team.
    pub group: Option<String>,
    /// Reviews list: `org/core, org/infra`.
    pub via: Option<String>,
    /// Reviews list: the review environment opened for this PR.
    pub review: Option<ReviewEnv>,
    pub stack: Option<StackMark>,
}

impl PrRow {
    #[must_use]
    pub fn conflicted(&self) -> bool {
        self.mergeable.as_deref() == Some("CONFLICTING")
            || self.merge_state.as_deref() == Some("DIRTY")
    }

    pub(crate) fn flag(field: Option<bool>) -> bool {
        field.unwrap_or(false)
    }
}
