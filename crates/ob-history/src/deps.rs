//! What the views read besides history, handed over by the TypeScript side as one JSON file (config and links stay in TypeScript).

use ob_proto::gui::TaskCounts;
use serde::Deserialize;
use serde_json::Value;

use crate::ordered::Ordered;
use crate::prices::Prices;

/// One claimed workspace, for the idle list.
#[derive(Debug, Clone, Deserialize)]
pub struct Claim {
    pub ws: String,
    pub created: Option<String>,
    #[serde(default)]
    pub paused: bool,
}

/// The deps file.
#[derive(Debug, Clone, Deserialize)]
pub struct Deps {
    pub prices: Option<Prices>,
    /// Each workspace's `WorkspaceLinks`, as JSON.
    #[serde(default)]
    pub links: Ordered<Value>,
    #[serde(rename = "maxParallel")]
    pub max_parallel: Option<f64>,
    /// Local time's offset from UTC, for the hour of a check run.
    #[serde(rename = "utcOffsetMinutes", default)]
    pub utc_offset_minutes: f64,
    #[serde(rename = "usageGapMs")]
    pub usage_gap_ms: f64,
    #[serde(rename = "workingHours")]
    pub working_hours: Option<Value>,
    #[serde(rename = "idleDays")]
    pub idle_days: f64,
    #[serde(default)]
    pub claims: Vec<Claim>,
    /// Every workspace in the state, with its current task counts; none for one with no task list.
    #[serde(default)]
    pub tasks: Ordered<Option<TaskCounts>>,
}
