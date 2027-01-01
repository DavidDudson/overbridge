//! The automation log as the Audit screen reads it.

use serde::{Deserialize, Serialize};

wire_enum! {
    AutomationOutcome {
        Done => "done",
        Failed => "failed",
        Skipped => "skipped",
        NoOp => "no-op",
    }
}

/// One page of the automation log, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Automation {
    pub rows: Vec<AutomationRow>,
    /// Where the next, older page starts; absent on the last one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// The workspaces the newest entries name, to filter by.
    pub workspaces: Vec<String>,
    /// The actions the newest entries name, to filter by.
    pub actions: Vec<String>,
}

/// One entry, or a run of identical scans that found nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AutomationRow {
    pub id: String,
    /// Epoch ms; the last time of a run.
    pub at: u64,
    /// The first time of a run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<u64>,
    /// How many scans a run holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    pub trigger: String,
    pub action: String,
    pub outcome: AutomationOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub reason: String,
    /// The workspace still exists.
    #[serde(default)]
    pub live: bool,
    /// The PR the target names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}
