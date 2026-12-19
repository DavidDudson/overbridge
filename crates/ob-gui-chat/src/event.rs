//! The events a chat source sends, one JSON object each, tagged by `type`.

use serde::Deserialize;

/// One thing that happened in the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ChatEvent {
    /// The user sent a message.
    User {
        /// The message.
        text: String,
    },
    /// The assistant wrote more text: a delta of the message `id`.
    Assistant {
        /// The message the delta belongs to.
        id: String,
        /// The text to append.
        text: String,
    },
    /// The assistant thought more: a delta of the thought `id`.
    Thinking {
        /// The thought the delta belongs to.
        id: String,
        /// The text to append.
        text: String,
    },
    /// A tool call began.
    ToolStart {
        /// The call.
        id: String,
        /// The call that started this one, when a subagent made it.
        #[serde(default)]
        parent: Option<String>,
        /// The tool's name.
        name: String,
        /// What it was asked, as one line or block of text.
        #[serde(default)]
        input: String,
    },
    /// A tool call ended.
    ToolEnd {
        /// The call.
        id: String,
        /// What it returned.
        #[serde(default)]
        output: String,
        /// Whether it failed.
        #[serde(default)]
        failed: bool,
    },
    /// Something went wrong that is not one tool's failure.
    Error {
        /// What the user should read.
        text: String,
    },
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
        assert!(serde_json::from_str::<ChatEvent>(r#"{"type":"nope"}"#).is_err());
    }
}
