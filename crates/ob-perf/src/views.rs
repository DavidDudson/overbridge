//! `<meta>/perf.json`: the history views obd computes for every window (`src/perf-cache.ts`).

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{
    CheckPressure, CommandRow, CycleRow, DenialRow, ErrorRow, IdleWorkspace, LimitsView,
    MachineView, PrRow, ReclaimRow, RepoSummary, StageTally, Summary, TaskRow, UsageRow,
    WorkspaceSummary,
};

/// The window labels of `perf.json`, shortest first.
pub const WINDOWS: [&str; 4] = ["1h", "24h", "7d", "all"];

/// One window's views.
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
    pub tasks: Vec<TaskRow>,
    pub reclaims: Vec<ReclaimRow>,
    pub denials: Vec<DenialRow>,
    pub usage: Vec<UsageRow>,
    pub machine: Option<MachineView>,
    pub limits: Option<LimitsView>,
    pub errors: Vec<ErrorRow>,
}

/// The file: every window by its label, and the claims with no recent turn.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Views {
    /// Epoch ms the file was computed.
    pub at: Option<f64>,
    pub windows: BTreeMap<String, Window>,
    pub idle: Vec<IdleWorkspace>,
    pub idle_days: Option<f64>,
}

impl Views {
    /// The views in the text of `perf.json`.
    ///
    /// # Errors
    ///
    /// Why the text does not parse.
    pub fn parse(text: &str) -> Result<Self, ViewsError> {
        Ok(serde_json::from_str(text)?)
    }
}

/// Why the text of `perf.json` does not parse.
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct ViewsError(#[from] serde_json::Error);
