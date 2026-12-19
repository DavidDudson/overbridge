//! The `gui-chat:` config section: whether the structured chat pane exists and how it draws.
//!
//! Only the root `config.yml` sets it, and the chat is off by default: the Claude pane stays the real `claude`
//! TUI in a terminal until the cutover shows a need for structured chat (#590).

use ob_section::{Reload, Scope, Section};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How the GUI shell offers the chat pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct ChatSection {
    /// Whether the shell offers the structured chat pane at all; off keeps the terminal Claude pane only.
    pub enabled: bool,
    /// How many lines of a tool call's output show before the rest folds into a count.
    pub tool_output_lines: u32,
    /// How many sent messages the composer remembers for recall with up.
    pub history_size: u32,
    /// How many matches the composer offers while a `/command` or an `@file` is typed.
    pub suggestions: u32,
}

impl Default for ChatSection {
    fn default() -> Self {
        Self {
            enabled: false,
            tool_output_lines: 8,
            history_size: 100,
            suggestions: 5,
        }
    }
}

impl Section for ChatSection {
    const NAME: &'static str = "gui-chat";
    const RELOAD: Reload = Reload::Restart;
    const SCOPE: Scope = Scope::Root;
    const ENV: bool = false;
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn defaults_are_pinned_and_off() {
        assert_eq!(
            serde_json::to_value(ChatSection::default()).unwrap_or_default(),
            json!({ "enabled": false, "tool-output-lines": 8, "history-size": 100, "suggestions": 5 })
        );
    }

    #[test]
    fn a_set_key_overrides_one_default_only() {
        let got = ChatSection::load(&json!({ "gui-chat": { "enabled": true } })).expect("loads");

        assert_eq!(
            got,
            ChatSection {
                enabled: true,
                ..ChatSection::default()
            }
        );
    }

    #[test]
    fn an_unknown_key_is_refused() {
        ChatSection::load(&json!({ "gui-chat": { "stream": true } })).unwrap_err();
    }
}
