//! What the pane header and its pull request popover say of a workspace: plain data, no toolkit and no I/O.

use crate::Priority;

/// The header of one workspace; each part is absent when the server does not know it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    /// The work item's id.
    pub item: Option<String>,
    pub title: Option<String>,
    pub priority: Option<Priority>,
    /// One entry per repo with a PR, in the server's order.
    pub repos: Vec<HeaderRepo>,
}

/// The pull requests of one repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderRepo {
    pub repo: String,
    /// In the server's order, which is bottom first in a stack.
    pub prs: Vec<HeaderPr>,
}

/// One pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderPr {
    pub number: u64,
    pub title: String,
    pub draft: bool,
    /// Every PR of the stack, bottom first; empty when unstacked.
    pub stack: Vec<u64>,
    pub layer: Option<HeaderLayer>,
    pub reviewers: Vec<Reviewer>,
    /// None when no check ran or the server does not say.
    pub checks: Option<HeaderChecks>,
}

/// Where a pull request sits in its stack, counted from 1 at the bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeaderLayer {
    pub number: u32,
    pub of: u32,
}

/// An AI reviewer on a pull request and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reviewer {
    pub name: String,
    pub state: String,
}

/// How a pull request's checks stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderChecks {
    pub passed: u64,
    pub pending: u64,
    /// The names of the failed checks.
    pub failing: Vec<String>,
}
