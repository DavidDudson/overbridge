//! `<meta>/perf.json`: the history views obd computes for every window (`src/perf-cache.ts`).

use std::collections::BTreeMap;
use std::path::Path;

use ob_perf::{
    CheckPressure, CommandRow, CycleRow, DenialRow, ErrorRow, IdleWorkspace, LimitsView,
    MachineView, PrRow, ReclaimRow, RepoSummary, StageTally, Summary, UsageRow, WorkspaceSummary,
};
use serde::Deserialize;

/// One window's views.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Window {
    pub(crate) workspaces: Vec<WorkspaceSummary>,
    pub(crate) repos: Vec<RepoSummary>,
    pub(crate) dashboard: Summary,
    pub(crate) commands: Vec<CommandRow>,
    pub(crate) prs: Vec<PrRow>,
    pub(crate) cycles: Vec<CycleRow>,
    pub(crate) pressure: CheckPressure,
    pub(crate) stages: Vec<StageTally>,
    pub(crate) reclaims: Vec<ReclaimRow>,
    pub(crate) denials: Vec<DenialRow>,
    pub(crate) usage: Vec<UsageRow>,
    pub(crate) machine: Option<MachineView>,
    pub(crate) limits: Option<LimitsView>,
    pub(crate) errors: Vec<ErrorRow>,
}

/// The file: every window by its label, and the claims with no recent turn.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Views {
    pub(crate) windows: BTreeMap<String, Window>,
    pub(crate) idle: Vec<IdleWorkspace>,
    pub(crate) idle_days: Option<f64>,
}

/// The views in `file`, or none when it is missing or not a valid file.
pub(crate) fn load(file: &Path) -> Option<Views> {
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}
