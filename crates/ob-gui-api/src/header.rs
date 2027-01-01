use crate::{HeaderJob, Priority, StepList};

/// Each part is absent when the server does not know it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    pub item: Option<String>,
    pub title: Option<String>,
    pub priority: Option<Priority>,
    /// In the server's order.
    pub repos: Vec<HeaderRepo>,
    pub card: Option<HeaderCard>,
    /// The workspace's agent-risk settings.
    pub risk: Vec<HeaderRisk>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderRisk {
    pub key: String,
    pub label: String,
    pub value: String,
    pub overridden: bool,
    /// The value a press sets.
    pub next: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderCard {
    pub headline: String,
    pub chips: Vec<String>,
    pub progress: Option<String>,
    pub steps: Option<StepList>,
    pub pending: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PrState {
    Merged,
    Mergeable,
    Failing,
    Conflict,
    Pending,
    Blocked,
    Closed,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderRepo {
    pub repo: String,
    /// In the server's order: bottom first in a stack.
    pub prs: Vec<HeaderPr>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderPr {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: PrState,
    pub claimed: bool,
    pub head: Option<String>,
    pub draft: bool,
    /// Bottom first; empty when unstacked.
    pub stack: Vec<u64>,
    pub layer: Option<HeaderLayer>,
    pub reviewers: Vec<Reviewer>,
    /// None when no check ran or the server does not say.
    pub checks: Option<HeaderChecks>,
}

/// Counted from 1 at the bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeaderLayer {
    pub number: u32,
    pub of: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reviewer {
    pub name: String,
    pub state: String,
    /// Empty when there is no page to open.
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderChecks {
    pub passed: u64,
    pub pending: u64,
    pub failing: Vec<String>,
    /// Empty when the server does not say.
    pub jobs: Vec<HeaderJob>,
}
