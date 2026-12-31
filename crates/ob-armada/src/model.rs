//! What `<meta>/armada/<name>.json` holds.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What unblocks an item.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Every blocker has merged; every branch comes from the default branch.
    #[default]
    Merge,
    /// Every blocker has a PR up; an item is based on its unmerged blocker's branch.
    Pr,
}

/// How a repo's dependent items are built on their blockers in `pr` mode (its `stack.style`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Stacking {
    /// Never: the repo's items wait for merges.
    Off,
    /// A plain branch on the blocker's branch.
    Branch,
    /// A plain branch, and the PRs of a chain are linked into a GitHub stack.
    #[default]
    GhStack,
}

/// Where an item is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// Not being worked on: never started, or blocked.
    #[default]
    Pending,
    Running,
    PrOpen,
    Merged,
    /// Closed as completed with no PR.
    Dropped,
    /// Needs a person: its PR or issue closed unfinished, its workspace was removed early, or it could not be started.
    Stalled,
}

impl Status {
    /// Nothing is left to do, and nothing is left to wait for.
    #[must_use]
    pub const fn landed(self) -> bool {
        matches!(self, Self::Merged | Self::Dropped)
    }

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::PrOpen => "pr-open",
            Self::Merged => "merged",
            Self::Dropped => "dropped",
            Self::Stalled => "stalled",
        }
    }
}

/// Whether an item's PR is in a GitHub stack with its base.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Linked {
    #[default]
    Untried,
    Yes,
    /// Linking failed once, so it stays a plain PR on its base.
    Failed,
}

/// Where a pause stands with an item's workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shelf {
    /// Asked to wrap up, at this time in ms since the epoch.
    Asked(u64),
    /// Frozen by the pause, so a resume thaws it.
    Frozen,
    /// Thawed by hand during the pause, so it is left alone.
    Woken,
}

/// The blocker branch an item was built on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Base {
    /// The blocker's key.
    pub parent: String,
    pub branch: String,
    /// The blocker's head the item last heard of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip: Option<String>,
}

fn is_default<Value: Default + PartialEq>(value: &Value) -> bool {
    *value == Value::default()
}

/// One work item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub repo: String,
    pub id: String,
    pub title: String,
    /// The keys of the items this one waits on.
    pub after: Vec<String>,
    /// The keys in `after` it only got by being filed from them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub follows: Vec<String>,
    pub status: Status,
    /// Blocked by its agent: its workspace is frozen until thawed.
    pub held: bool,
    /// A pass saw the held workspace iceboxed, so one no longer iceboxed was woken by something else.
    pub frozen: bool,
    /// Its workspace waits on the user or is iceboxed.
    #[serde(skip_serializing_if = "is_default")]
    pub waiting: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shelf: Option<Shelf>,
    /// Times its agent reported a block, which tells one thaw message from the next.
    pub blocks: u32,
    /// The closed PR a retry gave up on.
    pub given_up: Option<u64>,
    pub workspace: Option<String>,
    pub branch: Option<String>,
    pub pr: Option<u64>,
    /// The PR's head at the last read.
    pub tip: Option<String>,
    pub base: Option<Base>,
    pub linked: Linked,
    /// The branch its PR merged into, while its change is not on the default branch.
    #[serde(skip_serializing_if = "is_default")]
    pub merged_into: Option<String>,
    /// Why it is stalled, blocked or being retried.
    pub why: Option<String>,
    /// Starts that failed for a passing reason since the last one that worked.
    #[serde(skip_serializing_if = "is_default")]
    pub tries: u32,
    /// Not started again before this, in ms since the epoch.
    #[serde(skip_serializing_if = "is_default")]
    pub retry_at: Option<u64>,
    /// The status someone was told it is stuck in.
    #[serde(skip_serializing_if = "is_default")]
    pub told: Option<Status>,
    /// When its workspace was started, in ms since the epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    /// When a pass saw it merged or dropped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub landed_at: Option<u64>,
}

impl Item {
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}#{}", self.repo, self.id)
    }

    /// Back to never started, remembering the PR given up on.
    pub fn retry(&mut self) {
        self.status = Status::Pending;
        self.why = None;
        self.tries = 0;
        self.retry_at = None;
        self.told = None;
        self.given_up = self.pr.take().or(self.given_up);
        self.workspace = None;
        self.branch = None;
        self.tip = None;
        self.base = None;
        self.merged_into = None;
        self.held = false;
        self.frozen = false;
        self.waiting = false;
        self.shelf = None;
        self.started_at = None;
        self.landed_at = None;
    }
}

/// A named list of items.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Armada {
    pub name: String,
    pub mode: Mode,
    pub paused: bool,
    /// Times it was paused, which tells one pause's messages from the next's.
    #[serde(skip_serializing_if = "is_default")]
    pub pauses: u32,
    /// The key of the item to finish first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
    /// Set for the loop queue: the most of its items at once, where a waiting one holds no place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_once: Option<u32>,
    /// Lower goes first; unset is the default every other workspace has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<u32>,
    /// In ms since the epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    /// Set only on the record of a closed armada.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<u64>,
    /// Every workspace an item has had, also one the list has since forgotten.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub workspaces: BTreeSet<String>,
    pub items: Vec<Item>,
}

impl Armada {
    /// Add each item's workspace to [`Armada::workspaces`].
    pub fn keep_workspaces(&mut self) {
        let held = self.items.iter().filter_map(|item| item.workspace.clone());

        self.workspaces.extend(held);
    }

    #[must_use]
    pub fn item(&self, key: &str) -> Option<&Item> {
        self.items.iter().find(|item| item.key() == key)
    }

    pub fn item_mut(&mut self, key: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|item| item.key() == key)
    }

    /// The key of the item `word` names: a key, or an id only one repo has.
    #[must_use]
    pub fn key_of(&self, word: &str) -> Option<String> {
        if let Some(found) = self.item(word) {
            return Some(found.key());
        }
        let mut named = self.items.iter().filter(|item| item.id == word);

        match (named.next(), named.next()) {
            (Some(only), None) => Some(only.key()),
            (Some(_), Some(_)) | (None, _) => None,
        }
    }

    /// Pause or resume. A new pause asks every agent again.
    pub fn set_paused(&mut self, paused: bool) {
        if paused && !self.paused {
            self.pauses = self.pauses.saturating_add(1);
            for item in &mut self.items {
                item.shelf = item.shelf.filter(|shelf| *shelf == Shelf::Frozen);
            }
        }
        self.paused = paused;
    }

    /// Every item landed.
    #[must_use]
    pub fn done(&self) -> bool {
        self.items.iter().all(|item| item.status.landed())
    }

    /// Finished for good, so a pass may close it: not the loop, not emptied by hand, and no workspace
    /// still frozen by its pause.
    #[must_use]
    pub fn closable(&self) -> bool {
        let frozen = |item: &Item| item.shelf == Some(Shelf::Frozen);

        self.at_once.is_none()
            && !self.items.is_empty()
            && self.done()
            && !self.items.iter().any(frozen)
    }

    /// Date each item of `open` that has since landed.
    pub fn stamp_landed(&mut self, open: &[String], now_ms: u64) {
        for item in &mut self.items {
            if item.status.landed() && open.contains(&item.key()) {
                item.landed_at = Some(now_ms);
            }
        }
    }

    /// The keys of the items still to land.
    #[must_use]
    pub fn open_keys(&self) -> Vec<String> {
        self.items
            .iter()
            .filter(|item| !item.status.landed())
            .map(Item::key)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::testing::{armada, put};

    #[rstest]
    #[case::every_item_landed(&[Status::Merged, Status::Dropped], None, None, true)]
    #[case::a_stalled_item(&[Status::Merged, Status::Stalled], None, None, false)]
    #[case::an_open_pr(&[Status::PrOpen], None, None, false)]
    #[case::emptied_by_hand(&[], None, None, false)]
    #[case::the_loop(&[Status::Merged], Some(1), None, false)]
    #[case::a_frozen_workspace(&[Status::Merged], None, Some(Shelf::Frozen), false)]
    fn only_a_finished_armada_closes(
        #[case] states: &[Status],
        #[case] at_once: Option<u32>,
        #[case] shelf: Option<Shelf>,
        #[case] closes: bool,
    ) {
        let ids = ["1", "2"];
        let none: &[&str] = &[];
        let items: Vec<(&str, &[&str])> = ids
            .iter()
            .take(states.len())
            .map(|id| (*id, none))
            .collect();
        let mut found = armada(Mode::Merge, &items);
        for (id, status) in ids.iter().zip(states) {
            put(&mut found, id, *status);
        }
        found.at_once = at_once;
        if let Some(item) = found.items.first_mut() {
            item.shelf = shelf;
        }

        assert_eq!(found.closable(), closes);
    }

    #[test]
    fn only_an_item_that_landed_just_now_is_dated() {
        let mut found = armada(Mode::Merge, &[("1", &[]), ("2", &[]), ("3", &[])]);
        put(&mut found, "1", Status::Merged);
        let open = found.open_keys();
        put(&mut found, "2", Status::Merged);

        found.stamp_landed(&open, 7);

        let dated: Vec<Option<u64>> = found.items.iter().map(|item| item.landed_at).collect();
        assert_eq!(dated, [None, Some(7), None]);
    }
}
