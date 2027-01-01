//! What the GUI asks of a live session.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum PermissionMode {
    Default,
    AcceptEdits,
    Plan,
    Auto,
    BypassPermissions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Allow,
    Deny,
}

/// One JSON object, tagged by `type`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ChatCommand {
    /// Sent now, or queued until the turn ends.
    Send {
        text: String,
    },
    /// Interrupts the turn so the oldest queued message goes next.
    SendNow,
    /// Drops the oldest queued message.
    Unqueue,
    /// Stops the turn; what is queued stays until the next send.
    Interrupt,
    /// Takes hold once no turn runs; a field left out keeps its value, `default` resets it.
    SetModel {
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
    },
    SetPermissionMode {
        mode: PermissionMode,
    },
    PermissionReply {
        request: String,
        verdict: Verdict,
        /// The permission mode an allow moves the session to, as when a plan is approved.
        #[serde(default)]
        mode: Option<PermissionMode>,
        /// Why it was denied.
        #[serde(default)]
        message: Option<String>,
        /// Runs this in place of the command asked for.
        #[serde(default)]
        command: Option<String>,
    },
    QuestionReply {
        request: String,
        /// The chosen label, or the user's own words, by question text.
        #[serde(default)]
        answers: BTreeMap<String, String>,
        /// One reply in words instead of an answer to each question.
        #[serde(default)]
        response: Option<String>,
    },
}
