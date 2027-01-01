//! The per-workspace files the agent hook keeps under `<meta>/agent`.

use serde::{Deserialize, Serialize};

use crate::extra::Extra;

open_enum! {
    /// What the agent in a workspace is doing.
    AgentState {
        Empty => "empty",
        Idle => "idle",
        Busy => "busy",
        Done => "done",
        Bg => "bg",
        Waiting => "waiting",
        Login => "login",
        End => "end",
    }
}

/// `agent/<ws>.json`: the agent's state, as the hook last wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "schema", schemars(rename = "AgentFile"))]
pub struct File {
    pub state: AgentState,
    /// Epoch ms of the write; the reader judges staleness by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    /// Epoch ms the state began; the hook keeps it while the same state is rewritten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    /// The `SessionEnd` reason, with `end` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The tool a `waiting` state is blocked on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_since: Option<u64>,
    /// Pids of background shells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<Vec<u64>>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `agent/<ws>.turn.json`: the last turn's receipt, kept so the sidebar never scans history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TurnSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errors: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compacted_at: Option<u64>,
    #[serde(flatten)]
    pub extra: Extra,
}
