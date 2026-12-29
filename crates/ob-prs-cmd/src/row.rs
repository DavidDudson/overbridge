//! The PR row as the list caches it.

use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PrRow {
    pub repo: String,
    pub number: u64,
    pub url: String,
    pub draft: bool,
    /// `CONFLICTING` is a merge conflict.
    pub mergeable: Option<String>,
    /// GitHub's `mergeStateStatus`.
    pub merge_state: Option<String>,
    /// Unresolved, opened by people.
    pub human_threads: Option<u64>,
    /// The PR's head commit, so an action applies only to the commit it was asked for.
    pub head: Option<String>,
    /// In GitHub's merge queue.
    pub queued: Option<bool>,
    pub auto_merge: Option<bool>,
    /// A repo gate blocks the merge.
    pub gated: Option<bool>,
    /// Merged recently.
    pub merged: Option<bool>,
    pub ci: Option<String>,
    /// GitHub's `reviewDecision`.
    pub decision: Option<String>,
    /// The workspace on the PR is not idle.
    pub busy: Option<bool>,
}

impl PrRow {
    pub(crate) fn flag(field: Option<bool>) -> bool {
        field.unwrap_or(false)
    }
}
