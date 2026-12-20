//! The PR row as the `@prs` list caches it (`PrRow` of `src/pr-rows.ts`), the fields the pane reads.

use serde::Deserialize;

/// Where a drawn row sits in a stack of PRs, set when the list is folded and never cached.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackMark {
    /// The URL of the stack's bottom PR, which names the stack.
    pub key: String,
    /// 0 for the bottom PR, then one more per layer it sits on.
    pub depth: usize,
    /// Place among the stack's layers, bottom first.
    pub position: usize,
    /// PRs in the stack.
    pub size: usize,
    pub expanded: bool,
    /// The last of its siblings, so its tree glyph closes the branch.
    pub last: bool,
    /// Every layer's own row while the stack is folded: the bottom one is what keys act on, never the summary.
    #[serde(default)]
    pub layers: Option<Vec<PrRow>>,
}

/// One of the automated reviewers' state on a PR (Copilot, `CodeRabbit`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Bot {
    pub name: String,
    pub state: String,
    #[serde(default)]
    pub detail: Option<String>,
}

/// A review environment's progress on a request: where its preparation is and how many findings will be sent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReviewEnv {
    pub status: String,
    pub kept: u64,
    pub total: u64,
}

/// One PR of a list.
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
    /// GitHub's `mergeable`: `CONFLICTING` is a merge conflict.
    pub mergeable: Option<String>,
    /// GitHub's `mergeStateStatus` (`BEHIND`, `BLOCKED`, `CLEAN`, ...).
    pub merge_state: Option<String>,
    /// Unresolved review threads opened by people.
    pub human_threads: Option<u64>,
    /// Unresolved review threads opened by bots.
    pub bot_threads: Option<u64>,
    /// The PR's head commit, so an action acts on the commit it was asked for.
    pub head: Option<String>,
    /// The PR's head branch.
    pub branch: Option<String>,
    /// The branch the PR merges into: another PR's head branch when the two are stacked.
    pub base: Option<String>,
    /// The head branch is in a fork, so no PR of the base repo can sit on it.
    pub cross_repo: Option<bool>,
    /// A reviewer is asked and has not answered yet.
    pub review_requested: Option<bool>,
    /// In GitHub's merge queue.
    pub queued: Option<bool>,
    /// Auto-merge is on.
    pub auto_merge: Option<bool>,
    /// A gate of the repo's keeps the PR from merging.
    pub gated: Option<bool>,
    /// Merged recently: shown in the list's last section.
    pub merged: Option<bool>,
    pub ci: Option<String>,
    /// Names of the failed checks on the head commit.
    pub failing: Option<Vec<String>>,
    /// GitHub's `reviewDecision`.
    pub decision: Option<String>,
    /// Copilot and `CodeRabbit`, as `reviewerStatuses` read them.
    pub bots: Option<Vec<Bot>>,
    /// Reviews list: whether the review was asked of me directly or of a team of mine.
    pub group: Option<String>,
    /// Reviews list: the teams the request came through, `org/core, org/infra`.
    pub via: Option<String>,
    /// Reviews list: the review environment opened for this PR.
    pub review: Option<ReviewEnv>,
    pub stack: Option<StackMark>,
}

impl PrRow {
    /// A merge conflict, by GitHub's `mergeable` or its merge state.
    #[must_use]
    pub fn conflicted(&self) -> bool {
        self.mergeable.as_deref() == Some("CONFLICTING")
            || self.merge_state.as_deref() == Some("DIRTY")
    }

    pub(crate) fn flag(field: Option<bool>) -> bool {
        field.unwrap_or(false)
    }
}
