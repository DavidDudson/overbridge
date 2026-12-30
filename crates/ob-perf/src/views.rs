use std::collections::BTreeMap;

use ob_proto::gui::perf::{PerfSpawns, PerfTrends};
use serde::Deserialize;

use crate::{
    CallRow, CheckPressure, CommandRow, CycleRow, DenialRow, ErrorRow, IdleWorkspace, LimitsView,
    MachineView, PrRow, ReclaimRow, RepoSummary, StageTally, Summary, UsageRow, WorkspaceSummary,
};

/// Shortest first.
pub const WINDOWS: [&str; 4] = ["1h", "24h", "7d", "all"];

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Window {
    pub workspaces: Vec<WorkspaceSummary>,
    pub repos: Vec<RepoSummary>,
    pub dashboard: Summary,
    pub commands: Vec<CommandRow>,
    pub prs: Vec<PrRow>,
    pub cycles: Vec<CycleRow>,
    pub pressure: CheckPressure,
    pub stages: Vec<StageTally>,
    pub reclaims: Vec<ReclaimRow>,
    pub denials: Vec<DenialRow>,
    pub usage: Vec<UsageRow>,
    pub machine: Option<MachineView>,
    pub spawns: Option<PerfSpawns>,
    pub trends: Option<PerfTrends>,
    pub limits: Option<LimitsView>,
    pub errors: Vec<ErrorRow>,
    pub calls: Vec<CallRow>,
}

/// `<meta>/perf.json`, computed by obd.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Views {
    /// Epoch ms.
    pub at: Option<f64>,
    pub windows: BTreeMap<String, Window>,
    pub idle: Vec<IdleWorkspace>,
    pub idle_days: Option<f64>,
}

impl Views {
    /// # Errors
    ///
    /// The text does not parse.
    pub fn parse(text: &str) -> Result<Self, ViewsError> {
        Ok(serde_json::from_str(text)?)
    }
}

#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct ViewsError(#[from] serde_json::Error);
