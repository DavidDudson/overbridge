//! What a workspace wrote for the user: the `artifacts` views.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Figure;

wire_enum! {
    ArtifactKind {
        Plan => "plan",
        TestPlan => "test-plan",
        Handoff => "handoff",
        Review => "review",
        PrBody => "pr-body",
        Check => "check",
        Scratch => "scratch",
    }
}

/// One artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ArtifactRow {
    /// Unique within its workspace.
    pub id: String,
    pub ws: String,
    pub kind: ArtifactKind,
    pub title: String,
    /// Where it was found: plan mode, handoff, registered, tmp, mob-review or check.
    pub source: String,
    /// Absent for a check result, which has no file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Epoch ms of the last write.
    pub at: Figure,
    /// Markdown; only the view of one artifact carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// `artifacts[/<ws>[/<id>]]`: newest first.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Artifacts {
    pub artifacts: Vec<ArtifactRow>,
}
