//! One workspace's running and queued checks, and its latest finished runs.

use serde::{Deserialize, Serialize};

use super::checks::CheckOutcome;

/// A running or queued check. Times are epoch ms, so a client counts them down itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct WsCheck {
    pub id: String,
    pub check: String,
    pub repo: String,
    pub queued_at_ms: u64,
    /// Absent while it waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_since_ms: Option<u64>,
    /// The usual run time; absent when no run of it or a similar command is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_ms: Option<u64>,
    /// The estimate comes from similar commands.
    #[serde(default)]
    pub similar: bool,
    /// When a queued check should start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct WsCheckRun {
    pub check: String,
    pub repo: String,
    pub ended_at_ms: u64,
    pub waited_ms: u64,
    pub ran_ms: u64,
    pub outcome: CheckOutcome,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct WsChecks {
    /// Running first, then queued in start order.
    pub checks: Vec<WsCheck>,
    /// Newest first.
    pub recent: Vec<WsCheckRun>,
}
