//! What `overbridge check <repo> --graph-build <target>` hands the build tool that walks its project graph.

#![expect(
    clippy::module_name_repetitions,
    reason = "the providers read these names apart from their modules"
)]

use std::path::{Path, PathBuf};

use serde_json::Value;

/// Which projects to start from.
#[derive(Debug, Clone, Default)]
pub struct OrderOptions {
    /// Start from these projects; their dependencies come first unless `only`. None: every project with the target.
    pub projects: Option<Vec<String>>,
    /// Leave out the dependencies of the named projects.
    pub only: bool,
}

/// What `--graph-build` takes besides the target.
#[derive(Debug, Clone)]
pub struct GraphBuild {
    pub target: String,
    pub order: OrderOptions,
    /// Only projects affected since `base`.
    pub affected: bool,
    pub base: Option<String>,
    /// Where the tool writes its graph.
    pub graph_file: PathBuf,
    /// Where the tool prints the affected projects.
    pub affected_file: PathBuf,
}

/// What a graph build runs and reads.
pub trait Steps {
    /// Run one command as its own check, its stdout to `stdout` when given; its exit code.
    fn step(&self, cmd: &[String], stdout: Option<&Path>) -> i32;
    /// The JSON in `file`, when it parses.
    fn read(&self, file: &Path) -> Option<Value>;
    fn remove(&self, file: &Path);
    fn log(&self, line: &str);
}
