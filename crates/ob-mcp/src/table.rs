//! The tool table, edited by hand in `proto/mcp-tools.json` and embedded, so both servers list the same tools.

use std::collections::HashMap;

use serde::Deserialize;

use crate::json::Json;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Any,
    Workspace,
    Orchestrator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FlagType {
    Boolean,
    String,
    Number,
    List,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Positional {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub required: bool,
    #[serde(flatten)]
    pub shape: Shape,
    #[serde(default)]
    pub example: Option<Json>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct Shape {
    #[serde(default)]
    pub rest: bool,
    #[serde(default)]
    pub text: bool,
    #[serde(default)]
    pub numeric: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Flag {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub numeric: bool,
    #[serde(rename = "type")]
    pub kind: FlagType,
    #[serde(default)]
    pub example: Option<Json>,
    /// An empty string is a value to pass on, such as a body to clear.
    #[serde(default, rename = "allowEmpty")]
    pub allow_empty: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool mirrors one key of the tool table"
)]
pub struct Spec {
    pub tool: String,
    pub cli: Vec<String>,
    pub description: String,
    #[serde(default)]
    pub positionals: Vec<Positional>,
    #[serde(default)]
    pub flags: Vec<Flag>,
    #[serde(default)]
    pub json: bool,
    #[serde(rename = "readOnly")]
    pub read_only: bool,
    pub scope: Scope,
    /// Whether a cancelled call, or a client that left, kills the command. Only for one that is safe to stop midway.
    #[serde(default)]
    pub cancellable: bool,
    #[serde(default, rename = "defersRead")]
    pub defers_read: bool,
}

/// A fact about a failed call that the CLI's own message lacks.
#[derive(Debug)]
pub struct Hint {
    pub tool: String,
    pub contains: String,
    pub hint: String,
}

#[derive(Debug)]
pub struct Table {
    pub tools: Vec<Spec>,
    pub hints: Vec<Hint>,
    /// By argument name.
    pub examples: HashMap<String, Json>,
}

#[derive(Deserialize)]
struct RawHint {
    tool: String,
    contains: String,
    hint: String,
}

#[derive(Deserialize)]
struct Raw {
    tools: Vec<Spec>,
    hints: Vec<RawHint>,
    examples: HashMap<String, Json>,
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("tool table: {0}")]
    Json(#[source] serde_json::Error),
}

impl Table {
    /// # Errors
    /// The text is not a valid table.
    pub fn parse(text: &str) -> Result<Self, LoadError> {
        let raw: Raw = serde_json::from_str(text).map_err(LoadError::Json)?;
        let hints = raw
            .hints
            .into_iter()
            .map(|head| Hint {
                tool: head.tool,
                contains: head.contains,
                hint: head.hint,
            })
            .collect();

        Ok(Self {
            tools: raw.tools,
            hints,
            examples: raw.examples,
        })
    }

    /// # Errors
    /// As `parse`.
    pub fn embedded() -> Result<Self, LoadError> {
        Self::parse(include_str!("../../../proto/mcp-tools.json"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_table_loads_with_its_hints() {
        let item = Table::embedded().unwrap();
        assert!(item.tools.len() > 60, "tools: {}", item.tools.len());
        assert!(
            item.hints.iter().any(|head| head.tool == "start"),
            "start hint"
        );
        assert_eq!(item.examples.get("repo"), Some(&Json::from("app")));
    }

    #[test]
    fn a_failure_gets_the_hint_its_text_contains() {
        let table = Table::embedded().unwrap();

        for (tool, text, hint) in [
            ("gh_issues", "unknown field x", "Fields are listed above."),
            ("gh_issues", "no repo here", "Pass repo as owner/name"),
            (
                "start",
                "b already exists on origin",
                "The branch is already pushed",
            ),
            (
                "start",
                "b is claimed by workspace w",
                "Another workspace holds",
            ),
            ("phase", "usage: phase", "Pass phase (plan, implement"),
            ("phase", "USAGE", " Example:"),
        ] {
            let spec = table.tools.iter().find(|spec| spec.tool == tool).unwrap();
            let out = crate::args::failure_text(&table, spec, text);
            let added = out.strip_prefix(text).unwrap().trim_start_matches('\n');

            assert_eq!(added.get(..hint.len()), Some(hint), "{tool} {text}");
        }
    }

    #[test]
    fn an_empty_pr_body_is_passed_on_and_an_empty_title_is_not() {
        let table = Table::embedded().unwrap();
        let spec = table
            .tools
            .iter()
            .find(|spec| spec.tool == "gh_pr_edit")
            .unwrap();
        let given = Json::parse(r#"{"number":12,"title":"","body":""}"#).unwrap();
        let argv = crate::args::to_argv(&table, spec, &given).unwrap();

        assert_eq!(argv, ["gh", "pr", "edit", "--body", "", "12"]);
    }

    #[test]
    fn a_bad_table_is_an_error_not_a_panic() {
        Table::parse("{}").unwrap_err();
    }
}
