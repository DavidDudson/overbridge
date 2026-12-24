//! The tool table: every row of the removed `src/native-tools.ts` with the failure hints and example values.
//!
//! It is frozen into `proto/mcp-tools.json`
//! (hand-edited since) and embedded here, so the two servers list the same tools.

use std::collections::HashMap;

use regress::Regex;
use serde::Deserialize;

use crate::json::Json;

/// Who may call a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Any,
    Workspace,
    Orchestrator,
}

/// What a flag accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FlagType {
    Boolean,
    String,
    Number,
    List,
}

/// A word after the CLI's command words.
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

/// How a positional's words are read.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct Shape {
    #[serde(default)]
    pub rest: bool,
    #[serde(default)]
    pub text: bool,
    #[serde(default)]
    pub numeric: bool,
}

/// A `--name` flag.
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
}

/// One tool.
#[derive(Debug, Clone, Deserialize)]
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
}

/// A fact about a failed call that the CLI's own message lacks.
#[derive(Debug)]
pub struct Hint {
    pub tool: String,
    pub pattern: Regex,
    pub hint: String,
}

/// The whole table.
#[derive(Debug)]
pub struct Table {
    pub tools: Vec<Spec>,
    pub hints: Vec<Hint>,
    /// A working value by argument name.
    pub examples: HashMap<String, Json>,
}

#[derive(Deserialize)]
struct RawPattern {
    source: String,
    flags: String,
}

#[derive(Deserialize)]
struct RawHint {
    tool: String,
    #[serde(rename = "match")]
    pattern: RawPattern,
    hint: String,
}

#[derive(Deserialize)]
struct Raw {
    tools: Vec<Spec>,
    hints: Vec<RawHint>,
    examples: HashMap<String, Json>,
}

/// Why a tool table did not load.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The text is not a valid table.
    #[error("tool table: {0}")]
    Json(#[source] serde_json::Error),
    /// A hint pattern does not compile.
    #[error("tool table: hint pattern {source_text}: {reason}")]
    Pattern {
        /// The pattern's source text.
        source_text: String,
        /// What the regex engine said.
        reason: String,
    },
}

impl Table {
    /// Read a table from its JSON text.
    ///
    /// # Errors
    ///
    /// Returns a `LoadError` when the text is not a valid table or a hint pattern does not compile.
    pub fn parse(text: &str) -> Result<Self, LoadError> {
        let raw: Raw = serde_json::from_str(text).map_err(LoadError::Json)?;
        let mut hints = Vec::new();

        for head in raw.hints {
            let pattern = Regex::with_flags(&head.pattern.source, head.pattern.flags.as_str())
                .map_err(|err| LoadError::Pattern {
                    source_text: head.pattern.source.clone(),
                    reason: err.to_string(),
                })?;
            hints.push(Hint {
                tool: head.tool,
                pattern,
                hint: head.hint,
            });
        }

        Ok(Self {
            tools: raw.tools,
            hints,
            examples: raw.examples,
        })
    }

    /// The table this build was made with.
    ///
    /// # Errors
    ///
    /// Returns the same errors as `parse` when the embedded table is invalid.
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
    fn a_bad_table_is_an_error_not_a_panic() {
        Table::parse("{}").unwrap_err();
        let bad = r#"{"tools":[],"hints":[{"tool":"x","match":{"source":"(","flags":""},"hint":"h"}],"examples":{}}"#;
        assert!(
            Table::parse(bad)
                .unwrap_err()
                .to_string()
                .contains("hint pattern")
        );
    }
}
