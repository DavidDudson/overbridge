//! The tool table: every row of `src/native-tools.ts` with the failure hints and example values, generated into `proto/mcp-tools.json`
//! (`bun tools/record-fixtures.ts`) and embedded here, so the two servers list the same tools.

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
#[expect(
    clippy::struct_excessive_bools,
    reason = "one field per key of the generated JSON table"
)]
pub struct Positional {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub rest: bool,
    #[serde(default)]
    pub text: bool,
    #[serde(default)]
    pub numeric: bool,
    #[serde(default)]
    pub example: Option<Json>,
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
    #[serde(default)]
    pub alias: Option<String>,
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

impl Table {
    /// Read a table from its JSON text.
    pub fn parse(text: &str) -> Result<Self, String> {
        let raw: Raw = serde_json::from_str(text).map_err(|e| format!("tool table: {e}"))?;
        let mut hints = Vec::new();

        for h in raw.hints {
            let pattern = Regex::with_flags(&h.pattern.source, h.pattern.flags.as_str())
                .map_err(|e| format!("tool table: hint pattern {}: {e}", h.pattern.source))?;
            hints.push(Hint {
                tool: h.tool,
                pattern,
                hint: h.hint,
            });
        }

        Ok(Self {
            tools: raw.tools,
            hints,
            examples: raw.examples,
        })
    }

    /// The table this build was made with.
    pub fn embedded() -> Result<Self, String> {
        Self::parse(include_str!("../../../proto/mcp-tools.json"))
    }
}

impl Spec {
    /// Whether a caller of kind `scope`-matching `who` may use this tool.
    pub fn allowed_for(&self, who: crate::server::Who) -> bool {
        match self.scope {
            Scope::Any => true,
            Scope::Workspace => who == crate::server::Who::Workspace,
            Scope::Orchestrator => who == crate::server::Who::Orchestrator,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_table_loads_with_its_hints() {
        let t = Table::embedded().unwrap();
        assert!(t.tools.len() > 60, "tools: {}", t.tools.len());
        assert!(t.hints.iter().any(|h| h.tool == "start"), "start hint");
        assert_eq!(t.examples.get("repo"), Some(&Json::from("app")));
    }

    #[test]
    fn a_bad_table_is_an_error_not_a_panic() {
        assert!(Table::parse("{}").is_err());
        let bad = r#"{"tools":[],"hints":[{"tool":"x","match":{"source":"(","flags":""},"hint":"h"}],"examples":{}}"#;
        assert!(Table::parse(bad).unwrap_err().contains("hint pattern"));
    }
}
