//! The native-tools table, generated from `src/native-tools.ts`: `overbridge native-tools json` writes
//! `proto/native-tools.json`, and this module reads it. TypeScript stays the source until the port retires it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `proto/native-tools.json`, as committed.
pub const TABLE_JSON: &str = include_str!("../../../proto/native-tools.json");

/// Who may call a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// A workspace's agent or the orchestrator.
    Any,
    /// A workspace's agent only.
    Workspace,
    /// The orchestrator only.
    Orchestrator,
}

/// How a flag's value is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FlagType {
    Boolean,
    String,
    Number,
    List,
}

/// A positional argument of a tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Positional {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numeric: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<Value>,
}

/// A named flag of a tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flag {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numeric: Option<bool>,
    #[serde(rename = "type")]
    pub kind: FlagType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<Value>,
}

/// One tool: the MCP name, the CLI words it replaces and its arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSpec {
    pub tool: String,
    pub cli: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    pub description: String,
    pub positionals: Vec<Positional>,
    pub flags: Vec<Flag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<bool>,
    pub read_only: bool,
    pub scope: Scope,
}

/// A CLI command with no tool, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    pub cli: String,
    pub why: String,
}

/// The whole table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    /// The MCP server's name: tool names are `mcp__<server>__<tool>`.
    pub server: String,
    pub tools: Vec<ToolSpec>,
    /// Commands that stay a Bash call (`check`, `shell`).
    pub stays_shell: Vec<Left>,
    /// Commands with no tool yet.
    pub planned: Vec<Left>,
}

impl Table {
    /// The committed table.
    ///
    /// # Errors
    /// The JSON does not fit the types: the file and this module have drifted.
    pub fn load() -> Result<Self, serde_json::Error> {
        serde_json::from_str(TABLE_JSON)
    }

    /// The tool called `name`.
    pub fn tool(&self, name: &str) -> Option<&ToolSpec> {
        self.tools.iter().find(|entry| entry.tool == name)
    }

    /// The full MCP name of tool `name`.
    pub fn mcp_name(&self, name: &str) -> String {
        format!("mcp__{}__{name}", self.server)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn the_typed_table_holds_everything_the_file_does() {
        let raw: Value = serde_json::from_str(TABLE_JSON).unwrap();
        let typed = serde_json::to_value(Table::load().unwrap()).unwrap();

        assert_eq!(typed, raw);
    }

    #[test]
    fn tool_names_are_unique_and_cli_words_are_not_repeated() {
        let table = Table::load().unwrap();
        let mut names: Vec<&str> = table.tools.iter().map(|tool| tool.tool.as_str()).collect();
        let mut words: Vec<&[String]> =
            table.tools.iter().map(|tool| tool.cli.as_slice()).collect();
        let (name_count, word_count) = (names.len(), words.len());
        names.sort_unstable();
        names.dedup();
        words.sort_unstable();
        words.dedup();

        assert_eq!((names.len(), words.len()), (name_count, word_count));
    }

    #[test]
    fn status_is_a_read_only_tool_anyone_may_call() {
        let table = Table::load().unwrap();
        let status = table.tool("status").unwrap();

        assert_eq!(
            (
                status.read_only,
                status.scope,
                status.alias.as_deref(),
                table.mcp_name("status")
            ),
            (true, Scope::Any, None, "mcp__overbridge__status".to_owned())
        );
        assert_eq!(
            status
                .flags
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["all"]
        );
    }

    #[test]
    fn commands_that_stay_in_bash_have_no_tool() {
        let table = Table::load().unwrap();
        let stays: Vec<&str> = table
            .stays_shell
            .iter()
            .map(|stay| stay.cli.as_str())
            .collect();

        assert_eq!(stays, ["check", "shell"]);
        assert!(
            table
                .tools
                .iter()
                .all(|tool| !stays.contains(&tool.cli.join(" ").as_str())),
            "a stays-Bash command has a tool"
        );
    }
}
