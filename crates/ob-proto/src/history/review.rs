//! The mob-review panel's records.

use serde::{Deserialize, Serialize};
use serde_json::Number;

use crate::extra::Extra;

open_enum! {
    /// What started a mob-review panel.
    ReviewTrigger { ShipPr => "ship-pr", ReviewPr => "review-pr", Manual => "manual" }
}

open_enum! {
    /// How a panel or one of its reviewers ended.
    ReviewRunStatus {
        Ok => "ok",
        Failed => "failed",
        TimedOut => "timed-out",
        Skipped => "skipped",
        MarkReused => "mark-reused",
    }
}

open_enum! {
    /// What became of a finding.
    FindingOutcome {
        Open => "open",
        Fixed => "fixed",
        Skipped => "skipped",
        Duplicate => "duplicate",
        CopilotDuplicate => "copilot-duplicate",
        StyleDropped => "style-dropped",
        Confirmed => "confirmed",
        Contradicted => "contradicted",
    }
}

/// Findings by severity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SeverityCounts {
    pub change_requested: u64,
    pub nit: u64,
    pub future: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One finding as history keeps it: where it is and the one-line summary, never the diff or the fix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FindingRecord {
    pub id: String,
    pub severity: String,
    pub category: String,
    pub file: String,
    pub line: u64,
    pub summary: String,
    pub outcome: FindingOutcome,
    #[serde(flatten)]
    pub extra: Extra,
}

/// What one reviewer of a panel reported (`found`) and what survived the filters (`kept`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ReviewerTally {
    pub name: String,
    pub in_scope: bool,
    pub found: SeverityCounts,
    pub kept: SeverityCounts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ReviewRunStatus>,
    /// Why the reviewer has no result, or was skipped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// Dollars, when the model price is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub findings: Option<Vec<FindingRecord>>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Why a persona the plan left out was left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SkippedWhy {
    pub name: String,
    pub reason: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One mob-review panel, written by `review aggregate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ReviewRecord {
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<u64>,
    pub own: bool,
    pub reviewers: Vec<ReviewerTally>,
    pub skipped: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<ReviewTrigger>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ReviewRunStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_why: Option<Vec<SkippedWhy>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_review: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<Number>,
    /// Filled in at read time, not written by the aggregate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A finding's later outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewOutcomeItem {
    pub id: String,
    pub outcome: FindingOutcome,
    #[serde(flatten)]
    pub extra: Extra,
}

/// What became of findings after the panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewOutcomeRecord {
    pub at: u64,
    pub run: String,
    pub outcomes: Vec<ReviewOutcomeItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inferred: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}
