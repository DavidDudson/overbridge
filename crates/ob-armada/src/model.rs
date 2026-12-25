//! What `<meta>/armada/<name>.json` holds.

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
    /// Needs a person: its PR or issue closed unfinished, or it could not be started.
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

/// One work item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub repo: String,
    pub id: String,
    pub title: String,
    /// The keys of the items this one waits on.
    pub after: Vec<String>,
    pub status: Status,
    /// Blocked by its agent: its workspace is frozen until thawed.
    pub held: bool,
    pub workspace: Option<String>,
    pub branch: Option<String>,
    pub pr: Option<u64>,
    /// The PR's head at the last read.
    pub tip: Option<String>,
    pub base: Option<Base>,
    /// The PR is in a GitHub stack with its base.
    pub linked: bool,
    /// Linking it failed once, so it stays a plain PR on its base.
    pub link_failed: bool,
    /// Why it is stalled.
    pub why: Option<String>,
}

impl Item {
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}#{}", self.repo, self.id)
    }
}

/// A named list of items.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Armada {
    pub name: String,
    pub mode: Mode,
    pub paused: bool,
    pub items: Vec<Item>,
}

impl Armada {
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

    /// Every item landed.
    #[must_use]
    pub fn done(&self) -> bool {
        self.items.iter().all(|item| item.status.landed())
    }
}
