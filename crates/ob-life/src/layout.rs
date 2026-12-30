//! What the lifecycle commands share about the workspaces and the orchestration tabs.

use ob_proto::state_view::Workspaces;

use crate::Ctx;
use crate::failure::Failure;
use crate::state::{js_key_order, mapping_or_empty, read_state_value, workspaces_in};

/// The tabs for work across workspaces, in order.
pub(crate) const ORCHESTRATION: [&str; 7] = [
    "@root",
    "@work",
    "@prs",
    "@requests",
    "@local-review",
    "@perf",
    "@explore",
];

pub(crate) fn is_tab(name: &str) -> bool {
    ORCHESTRATION.contains(&name)
}

/// The program that runs overbridge in a child: `OVERBRIDGE_SELF` split on spaces, else this executable.
pub(crate) fn own_command(ctx: &Ctx<'_>) -> Vec<String> {
    ob_launch::own_command(ctx.var)
}

/// A workspace agent's start folder: the first repo's worktree, or the workspace folder with no repo or when only it holds transcripts.
pub(crate) fn agent_dir(ctx: &Ctx<'_>, name: &str, repos: &[String]) -> String {
    ob_launch::agent_dir(ctx.env, ctx.var, name, repos)
}

/// `repos.toml` as a table; empty when there is no file.
pub(crate) fn repos_table(ctx: &Ctx<'_>) -> Result<toml::Table, Failure> {
    match std::fs::read_to_string(ctx.env.root.join("repos.toml")) {
        Ok(content) => content.parse().map_err(|fault: toml::de::Error| {
            Failure::say(format!("repos.toml: {}", fault.message()))
        }),
        Err(_missing) => Ok(toml::Table::new()),
    }
}

/// Every workspace that gets an agent, in the sidebar's order.
pub(crate) fn tabbed(ctx: &Ctx<'_>) -> Result<Vec<String>, Failure> {
    let state = read_state_value(ctx)?;
    let all = state
        .as_ref()
        .and_then(workspaces_in)
        .map(Workspaces::fields);
    let mut names: Vec<&String> = all.map_or_else(Vec::new, js_key_order);

    names.sort_by(|left, right| ob_cli::natural::compare(left, right));

    Ok(names
        .into_iter()
        .filter(|name| {
            mapping_or_empty(all.and_then(|found| found.get(*name)))
                .get("iceboxed")
                .is_none()
        })
        .cloned()
        .collect())
}

/// The leader chord of the window's keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Leader {
    pub(crate) ctrl: bool,
    pub(crate) key: String,
}

/// Letters `ctrl-` cannot take: the terminal and the shell read them.
const CONTROL_LETTERS: [&str; 8] = ["c", "d", "z", "h", "i", "j", "l", "m"];

impl Leader {
    /// None unless `ctrl-` or `alt-` with `space` or a free letter.
    fn parse(text: &str) -> Option<Self> {
        let lower = text.trim().to_lowercase();
        let (modifier, key) = lower.split_once('-')?;
        let letter = key.len() == 1 && key.chars().all(|ch| ch.is_ascii_lowercase());

        if !(letter || key == "space") || !(modifier == "ctrl" || modifier == "alt") {
            return None;
        }

        let ctrl = modifier == "ctrl";

        if (ctrl && CONTROL_LETTERS.contains(&key)) || (!ctrl && key == "w") {
            return None;
        }

        Some(Self {
            ctrl,
            key: key.to_owned(),
        })
    }
}

/// The configured leader: `ctrl-space` unless `off`; a bad setting uses the default.
pub(crate) fn leader_of(table: &toml::Table) -> Option<Leader> {
    let default = || Leader {
        ctrl: true,
        key: "space".to_owned(),
    };

    match table
        .get("keys")
        .and_then(toml::Value::as_table)
        .and_then(|keys| keys.get("leader"))
    {
        Some(toml::Value::String(text)) if text == "off" => None,
        Some(toml::Value::String(text)) => Some(Leader::parse(text).unwrap_or_else(default)),
        Some(
            toml::Value::Integer(_)
            | toml::Value::Float(_)
            | toml::Value::Boolean(_)
            | toml::Value::Datetime(_)
            | toml::Value::Array(_)
            | toml::Value::Table(_),
        )
        | None => Some(default()),
    }
}
