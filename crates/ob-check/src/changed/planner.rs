//! The build tool port of `check`: how a tool plans `--changed` and splits one command into its parts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use super::summary::Summary;
use super::{ChangedPlan, Deps, Step};

/// One package's part of a command that names several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    pub label: String,
    pub words: Vec<String>,
}

/// A [`Planner::split`].
pub type SplitWords = fn(&[String], Option<&BTreeSet<String>>) -> Option<Vec<Split>>;

/// A build tool, implemented by its provider. The first that detects a repo plans it.
#[derive(Debug, Clone, Copy)]
pub struct Planner {
    /// Whether the repo at this folder is this tool's.
    pub detects: fn(&Path) -> bool,
    /// It finds the projects of a target itself, so a target needs no `commands` entry.
    pub lists_projects: bool,
    /// The command templates by target that it narrows, from the repo's `check-changed` block.
    pub templates: fn(&Value) -> BTreeMap<String, String>,
    /// Plan and run the targets of a `--changed` run.
    pub changed: fn(&ChangedPlan, &dyn Deps) -> Summary,
    /// The projects whose lint the changed-file `ESLint` run does not stand in for, or the exit code when they
    /// cannot be listed.
    pub other_linters: fn(&ChangedPlan, &dyn Deps) -> Result<Vec<Step>, i32>,
    /// One command per package of `words`; `direct` packages run alone, the rest together.
    pub split: SplitWords,
    /// Whether `command` builds, so two in one worktree would wait on each other's lock.
    pub compiles: fn(&str) -> bool,
}
