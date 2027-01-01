//! One JSON object each, tagged by `type`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ChatEvent {
    User {
        text: String,
    },
    /// A delta of the message `id`.
    Assistant {
        id: String,
        text: String,
    },
    /// A delta of the thought `id`.
    Thinking {
        id: String,
        text: String,
    },
    ToolStart {
        id: String,
        /// Set when a subagent or a `REPL` script made the call.
        #[serde(default)]
        parent: Option<String>,
        name: String,
        /// One line or block of text.
        #[serde(default)]
        input: String,
        /// Why the agent says it made the call.
        #[serde(default)]
        reason: String,
    },
    ToolEnd {
        id: String,
        #[serde(default)]
        output: String,
        #[serde(default)]
        failed: bool,
    },
    /// What a call's start and end do not carry; a field left out keeps the call's own.
    Detail {
        id: String,
        /// The code of a `REPL` call.
        #[serde(default)]
        script: Option<String>,
        /// Lines added and removed by an edit.
        #[serde(default)]
        changed: Option<(u32, u32)>,
        /// The first line an edit changed, counted in the file it left.
        #[serde(default)]
        line: Option<u32>,
        /// How long the script ran.
        #[serde(default)]
        millis: Option<u64>,
    },
    /// What a live session runs with; the latest one holds.
    Session {
        id: String,
        model: String,
        mode: String,
    },
    /// The slash commands and skills a live session takes.
    Commands {
        commands: Vec<SlashCommand>,
    },
    /// The conversation was emptied; what came before is no longer in context.
    Cleared,
    /// What came before was summarised.
    Compacted,
    /// A tool waits to be allowed.
    PermissionRequest {
        request: String,
        tool: String,
        input: Value,
    },
    /// The agent waits for answers; `questions` is the `AskUserQuestion` list.
    Question {
        request: String,
        questions: Value,
    },
    /// The request no longer waits: it was answered or withdrawn.
    RequestClosed {
        request: String,
    },
    TurnEnd {
        #[serde(default)]
        failed: bool,
    },
    /// Not one tool's failure.
    Error {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct SlashCommand {
    /// Without its slash.
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// What may follow the name, empty when nothing does.
    #[serde(default)]
    pub hint: String,
    /// The agent's own, not one a project or plugin adds.
    #[serde(default)]
    pub builtin: bool,
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::user(r#"{"type":"user","text":"hi"}"#, ChatEvent::User { text: "hi".to_owned() })]
    #[case::tool_start_defaults(
        r#"{"type":"tool-start","id":"t1","name":"Bash"}"#,
        ChatEvent::ToolStart {
            id: "t1".to_owned(),
            parent: None,
            name: "Bash".to_owned(),
            input: String::new(),
            reason: String::new(),
        }
    )]
    #[case::tool_end_failed(
        r#"{"type":"tool-end","id":"t1","output":"no","failed":true}"#,
        ChatEvent::ToolEnd { id: "t1".to_owned(), output: "no".to_owned(), failed: true }
    )]
    fn an_event_reads_from_its_json(#[case] json: &str, #[case] want: ChatEvent) {
        assert_eq!(serde_json::from_str::<ChatEvent>(json).ok(), Some(want));
    }

    #[test]
    fn an_unknown_type_is_refused() {
        serde_json::from_str::<ChatEvent>(r#"{"type":"nope"}"#).unwrap_err();
    }
}
