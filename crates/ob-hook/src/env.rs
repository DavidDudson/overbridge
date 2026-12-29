//! The process environment the hook reads, once: where the root is, who the workspace is, how to run `overbridge` commands.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The advice the hook can give, each with a switch that turns it off without a new build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nudge {
    /// A Bash command that only reads part of a file.
    Read,
    /// A `cd` into the folder the session already runs in.
    Cd,
    /// A REPL script that makes many Bash calls.
    Chain,
    /// An empty Poll repeated, or a large Poll result.
    Poll,
    /// Where a missing file probably is.
    MissingHint,
    /// The refusal of a first whole read of a long Rust or TypeScript file.
    LspRefuse,
    /// The hold on a `Stop` while tasks are open.
    TaskHold,
}

impl Nudge {
    const ALL: [Self; 7] = [
        Self::Read,
        Self::Cd,
        Self::Chain,
        Self::Poll,
        Self::MissingHint,
        Self::LspRefuse,
        Self::TaskHold,
    ];

    const fn switch(self) -> &'static str {
        match self {
            Self::Read => "OVERBRIDGE_NO_READ_NUDGE",
            Self::Cd => "OVERBRIDGE_NO_CD_NUDGE",
            Self::Chain => "OVERBRIDGE_NO_REPL_CHAIN_NUDGE",
            Self::Poll => "OVERBRIDGE_NO_POLL_NUDGE",
            Self::MissingHint => "OVERBRIDGE_NO_MISSING_HINT",
            Self::LspRefuse => "OVERBRIDGE_NO_LSP_REFUSE",
            Self::TaskHold => "OVERBRIDGE_NO_TASK_HOLD",
        }
    }
}

/// Which processes count as the session's background shells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BgScope {
    /// The shells under the `claude` process the hook walks up to.
    Session,
    /// Only the shells of the hook's parent (`OVERBRIDGE_BG_SESSION=parent`).
    Parent,
}

/// What the hook knows of its process: root, workspace, and the commands it may start.
#[derive(Debug, Clone)]
pub struct Env {
    /// The workspaces root, symlinks resolved.
    pub root: PathBuf,
    /// `OVERBRIDGE_NAME`: the workspace this agent is bound to.
    pub name: Option<String>,
    /// `OVERBRIDGE_TAB`: an orchestration tab, which records state but has no top panel.
    pub tab: Option<String>,
    /// `OVERBRIDGE_NO_HOOK_TIMING` unset.
    pub timing: bool,
    /// The nudges switched off by their `OVERBRIDGE_NO_*` variable.
    pub off: Vec<Nudge>,
    /// The user's home folder.
    pub home: PathBuf,
    /// `CLAUDE_CONFIG_DIR`, else `~/.claude`.
    pub claude_config: PathBuf,
    /// `OVERBRIDGE_BG_SESSION=parent`: count only the shells of the hook's parent.
    pub bg_scope: BgScope,
    /// `OVERBRIDGE_NO_HUMAN_TEXT` unset: prompt wording is kept for the Stats tab.
    pub human_text: bool,
    /// `CLAUDE_PROJECT_DIR`: the folder the session started in.
    pub project_dir: Option<String>,
    /// Argv that runs `overbridge`: `OVERBRIDGE_SELF` (program and leading arguments, split on spaces), else `ob`.
    pub self_cmd: Vec<String>,
    /// `OVERBRIDGE_LSP_NUDGE` set and `OVERBRIDGE_NO_LSP_NUDGE` not: advise a language-server lookup for a symbol search or a whole
    /// read of a long file. Off by default.
    pub lsp_nudge: bool,
}

fn flag(get: &dyn Fn(&str) -> Option<String>, name: &str) -> bool {
    get(name).is_some_and(|value| !value.is_empty())
}

impl Env {
    /// Read the environment through `get`; `home` is the user's home folder.
    pub fn from_vars(get: &dyn Fn(&str) -> Option<String>, home: &Path) -> Self {
        let self_cmd = get("OVERBRIDGE_SELF")
            .filter(|value| !value.is_empty())
            .map_or_else(
                || vec!["ob".to_owned()],
                |value| value.split(' ').map(str::to_owned).collect(),
            );

        Self {
            root: ob_fs::resolve_root(get("OVERBRIDGE_ROOT").as_deref().map(OsStr::new), home),
            name: get("OVERBRIDGE_NAME").filter(|value| !value.is_empty()),
            tab: get("OVERBRIDGE_TAB").filter(|value| !value.is_empty()),
            timing: get("OVERBRIDGE_NO_HOOK_TIMING").is_none_or(|value| value.is_empty()),
            off: Nudge::ALL
                .iter()
                .copied()
                .filter(|number| flag(get, number.switch()))
                .collect(),
            home: home.to_path_buf(),
            claude_config: get("CLAUDE_CONFIG_DIR")
                .filter(|value| !value.is_empty())
                .map_or_else(|| home.join(".claude"), PathBuf::from),
            bg_scope: if get("OVERBRIDGE_BG_SESSION").as_deref() == Some("parent") {
                BgScope::Parent
            } else {
                BgScope::Session
            },
            human_text: !flag(get, "OVERBRIDGE_NO_HUMAN_TEXT"),
            project_dir: get("CLAUDE_PROJECT_DIR"),
            self_cmd,
            lsp_nudge: flag(get, "OVERBRIDGE_LSP_NUDGE") && !flag(get, "OVERBRIDGE_NO_LSP_NUDGE"),
        }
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
