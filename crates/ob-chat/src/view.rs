//! What `GET /view/chat/<ws>` answers.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::event::ChatEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionState {
    /// The workspace has had no session.
    #[default]
    None,
    Running,
    Ended,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChatView {
    pub state: SessionState,
    /// The cursor to read from next.
    pub next: usize,
    pub events: Vec<ChatEvent>,
    /// The messages that wait for the turn to end.
    pub queued: Vec<String>,
    #[serde(default)]
    pub turning: bool,
    /// The last lines of each running command, by its call.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tails: BTreeMap<String, String>,
}
