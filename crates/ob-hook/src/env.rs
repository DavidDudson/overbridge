//! The process environment the hook reads, once: where the root is, who the workspace is, how to reach the TypeScript CLI.

use std::path::{Path, PathBuf};

use ob_guard::Agent;

/// The environment variable naming the TypeScript CLI to run: a program and its leading arguments, split on spaces.
const TS_CLI_VAR: &str = "OVERBRIDGE_TS";

/// The TypeScript CLI when `OVERBRIDGE_TS` is unset: `overbridge` on `PATH`.
const DEFAULT_TS_CLI: &str = "overbridge";

/// The advice the hook can give, each with a switch that turns it off without a new build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nudge {
    /// A Bash command that only reads part of a file.
    Read,
    /// A `cd` into the folder the session already runs in.
    Cd,
    /// A REPL script that makes many Bash calls.
    Chain,
    /// Where a missing file probably is.
    MissingHint,
    /// The refusal of a first whole read of a long Rust or TypeScript file.
    LspRefuse,
}

impl Nudge {
    const ALL: [Self; 5] = [
        Self::Read,
        Self::Cd,
        Self::Chain,
        Self::MissingHint,
        Self::LspRefuse,
    ];

    const fn switch(self) -> &'static str {
        match self {
            Self::Read => "OVERBRIDGE_NO_READ_NUDGE",
            Self::Cd => "OVERBRIDGE_NO_CD_NUDGE",
            Self::Chain => "OVERBRIDGE_NO_REPL_CHAIN_NUDGE",
            Self::MissingHint => "OVERBRIDGE_NO_MISSING_HINT",
            Self::LspRefuse => "OVERBRIDGE_NO_LSP_REFUSE",
        }
    }
}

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
    /// The nudges switched off by their `OVERBRIDGE_NO_*` variable.
    pub off: Vec<Nudge>,
    /// The user's home folder.
    pub home: PathBuf,
    /// `OVERBRIDGE_BG_SESSION=parent`: count only the shells of the hook's parent.
    pub bg_parent: bool,
    /// `OVERBRIDGE_NO_HUMAN_TEXT` unset: prompt wording is kept for the Stats tab.
    pub human_text: bool,
    /// `CLAUDE_PROJECT_DIR`: the folder the session started in.
    pub project_dir: Option<String>,
    /// Argv that runs the TypeScript CLI as the hook's own `selfCommand` (`OVERBRIDGE_SELF`, else the TypeScript CLI).
    pub self_cmd: Vec<String>,
    /// `OVERBRIDGE_LSP_NUDGE` set and `OVERBRIDGE_NO_LSP_NUDGE` not: advise a language-server lookup for a symbol search or a whole
    /// read of a long file. Off by default.
    pub lsp_nudge: bool,
    /// Whose hook this is: agy has no advice channel, no typed-prompt record and its own Stop answer.
    pub agent: Agent,
}

fn flag(get: &dyn Fn(&str) -> Option<String>, name: &str) -> bool {
    get(name).is_some_and(|value| !value.is_empty())
}

impl Env {
    /// Read the environment through `get`; `home` is the user's home folder.
    pub fn from_vars(get: &dyn Fn(&str) -> Option<String>, home: &Path) -> Self {
        let dir = get("OVERBRIDGE_ROOT").map_or_else(|| home.join("workspaces"), PathBuf::from);
        let ts_cli: Vec<String> = get(TS_CLI_VAR)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_TS_CLI.to_owned())
            .split(' ')
            .map(str::to_owned)
            .collect();
        let self_cmd = get("OVERBRIDGE_SELF")
            .filter(|value| !value.is_empty())
            .map_or_else(
                || ts_cli.clone(),
                |value| value.split(' ').map(str::to_owned).collect(),
            );

        Self {
            root: std::fs::canonicalize(&dir).unwrap_or(dir),
            name: get("OVERBRIDGE_NAME").filter(|value| !value.is_empty()),
            tab: get("OVERBRIDGE_TAB").filter(|value| !value.is_empty()),
            timing: get("OVERBRIDGE_NO_HOOK_TIMING").is_none_or(|value| value.is_empty()),
            off: Nudge::ALL
                .iter()
                .copied()
                .filter(|number| flag(get, number.switch()))
                .collect(),
            home: home.to_path_buf(),
            bg_parent: get("OVERBRIDGE_BG_SESSION").as_deref() == Some("parent"),
            human_text: !flag(get, "OVERBRIDGE_NO_HUMAN_TEXT"),
            project_dir: get("CLAUDE_PROJECT_DIR"),
            ts_cli,
            self_cmd,
            lsp_nudge: flag(get, "OVERBRIDGE_LSP_NUDGE") && !flag(get, "OVERBRIDGE_NO_LSP_NUDGE"),
            agent: Agent::Claude,
        }
    }

    /// The same environment for `agent`.
    #[must_use]
    pub fn for_agent(self, agent: Agent) -> Self {
        Self { agent, ..self }
    }

    /// Whether `nudge` is switched off.
    #[must_use]
    pub fn is_off(&self, nudge: Nudge) -> bool {
        self.off.contains(&nudge)
    }

    /// The workspace or orchestration tab this hook records for.
    #[must_use]
    pub fn ws(&self) -> Option<&str> {
        self.name.as_deref().or(self.tab.as_deref())
    }

    /// `<root>/.overbridge`.
    #[must_use]
    pub fn meta(&self) -> PathBuf {
        self.root.join(".overbridge")
    }
}
