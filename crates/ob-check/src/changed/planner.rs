//! The build tool port of `check`: how a tool plans `--changed` and splits one command into its parts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ob_proto::history::NxStats;
use ob_shellview::Vocabulary;
use serde_json::Value;

use super::summary::Summary;
use super::{ChangedPlan, Deps, Step};
use crate::counts::Format;
use crate::graph::{GraphBuild, Steps};

/// One package's part of a command that names several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    pub label: String,
    pub words: Vec<String>,
}

/// A [`Planner::split`].
pub type SplitWords = fn(&[String], Option<&BTreeSet<String>>) -> Option<Vec<Split>>;

/// A [`Planner::targets`].
pub type TargetsOf = fn(&str, &[String]) -> Option<(String, Vec<String>)>;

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
    /// The tool and targets of a call to its program, as recorded on the check.
    pub targets: TargetsOf,
    /// The summary formats the recorded tool prints.
    pub counts: fn(&str) -> Option<&'static [Format]>,
    /// Whether a call to its program waits in the check queue.
    pub heavy: fn(&str, &[String]) -> Option<bool>,
    /// Walk the project graph, one check per project, and return the exit code.
    pub graph_build: Option<fn(&GraphBuild, &dyn Steps) -> i32>,
    /// The variables that cap a run at its share of the cores, except those the caller exports.
    pub run_env: fn(Option<u64>, Lookup<'_>) -> Vec<(String, String)>,
    /// Whether the command runs this tool's compiler, which shares the job server and the compiler cache.
    pub compiles_with: fn(&[String], Vocabulary) -> bool,
    /// Whether the caller already set this tool's job count or job server.
    pub brings_jobs: fn(&[String], Lookup<'_>) -> bool,
    /// The caller's variables the scope check reads.
    pub scope_env: &'static [&'static str],
    /// Whether `argv` is one project's step, as `--changed` plans for a lint target.
    pub plans_step: fn(&[String]) -> bool,
    pub profile: Option<Profile>,
    /// The test targets the command's flags name, each the stem of a spec file.
    pub spec_targets: fn(&[String]) -> Vec<String>,
    /// The variable that moves this tool's build output, so a base run keeps its own.
    pub build_dir_env: Option<&'static str>,
}

/// A variable's value by name.
pub type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

/// What a tool reports about one run in a file it is told to write.
#[derive(Debug, Clone, Copy)]
pub struct Profile {
    /// The variable naming the file.
    pub env: &'static str,
    /// The folder of the files under the meta folder.
    pub dir: &'static str,
    /// The variable's value for a file.
    pub value: fn(&Path) -> String,
    /// The stats of a run that began at this epoch ms, from the file's text.
    pub stats: fn(&str, i64, Lookup<'_>) -> Option<NxStats>,
}

impl Planner {
    /// A tool that knows nothing, for a provider to fill in.
    pub const NONE: Self = Self {
        detects: |_| false,
        lists_projects: false,
        templates: |_| BTreeMap::new(),
        changed: |_, _| super::exit_only(0),
        other_linters: |_, _| Ok(Vec::new()),
        split: |_, _| None,
        compiles: |_| false,
        targets: |_, _| None,
        counts: |_| None,
        heavy: |_, _| None,
        graph_build: None,
        run_env: |_, _| Vec::new(),
        compiles_with: |_, _| false,
        brings_jobs: |_, _| false,
        scope_env: &[],
        plans_step: |_| false,
        profile: None,
        spec_targets: |_| Vec::new(),
        build_dir_env: None,
    };
}
