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

/// The views in `file`.
///
/// # Errors
///
/// Why the file could not be read or parsed.
pub(crate) fn load(file: &Path) -> Result<Views, String> {
    let text = std::fs::read_to_string(file).map_err(|err| err.to_string())?;

    serde_json::from_str(&text).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests;
