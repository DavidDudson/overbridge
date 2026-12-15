//! The process environment the hook reads, once: where the root is, who the workspace is, how to reach the TypeScript CLI.

use std::path::{Path, PathBuf};

/// The environment variable that forces TypeScript whatever the config says.
pub const KILL_SWITCH: &str = "OVERBRIDGE_NO_RUST";

/// The environment variable naming the TypeScript CLI to run: a program and its leading arguments, split on spaces.
const TS_CLI_VAR: &str = "OVERBRIDGE_TS";

/// The TypeScript CLI when `OVERBRIDGE_TS` is unset: `overbridge` on `PATH`.
const DEFAULT_TS_CLI: &str = "overbridge";

/// What the hook knows of its process: root, workspace, and the commands it may start.
#[derive(Debug, Clone)]
pub struct Env {
    /// The workspaces root, symlinks resolved (`root()` in `src/paths.ts`).
    pub root: PathBuf,
    /// `OVERBRIDGE_NAME`: the workspace this agent is bound to.
    pub name: Option<String>,
    /// `OVERBRIDGE_TAB`: an orchestration tab, which records state but has no top panel.
    pub tab: Option<String>,
    /// `OVERBRIDGE_NO_HOOK_TIMING` unset.
    pub timing: bool,
    /// Argv of the TypeScript CLI.
    pub ts_cli: Vec<String>,
    /// Argv that runs the TypeScript CLI as the hook's own `selfCommand` (`OVERBRIDGE_SELF`, else the TypeScript CLI).
    pub self_cmd: Vec<String>,
}

fn legacy(get: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    get(&format!("OVERBRIDGE_{name}")).or_else(|| get(&format!("WS_{name}")))
}

impl Env {
    /// Read the environment through `get`; `home` is the user's home folder.
    pub fn from_vars(get: &dyn Fn(&str) -> Option<String>, home: &Path) -> Self {
        let dir = legacy(get, "ROOT").map_or_else(|| home.join("workspaces"), PathBuf::from);
        let ts_cli: Vec<String> = get(TS_CLI_VAR)
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_TS_CLI.to_owned())
            .split(' ')
            .map(str::to_owned)
            .collect();
        let self_cmd = legacy(get, "SELF").filter(|v| !v.is_empty()).map_or_else(
            || ts_cli.clone(),
            |v| v.split(' ').map(str::to_owned).collect(),
        );

        Self {
            root: std::fs::canonicalize(&dir).unwrap_or(dir),
            name: legacy(get, "NAME").filter(|v| !v.is_empty()),
            tab: get("OVERBRIDGE_TAB").filter(|v| !v.is_empty()),
            timing: get("OVERBRIDGE_NO_HOOK_TIMING").is_none_or(|v| v.is_empty()),
            ts_cli,
            self_cmd,
        }
    }

    /// The workspace or orchestration tab this hook records for.
    pub fn ws(&self) -> Option<&str> {
        self.name.as_deref().or(self.tab.as_deref())
    }

    /// `<root>/.overbridge`.
    pub fn meta(&self) -> PathBuf {
        self.root.join(".overbridge")
    }
}
