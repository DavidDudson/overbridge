//! Appends to `<meta>/milestones.json` what a fresh PR list read shows that the last one did not.

use std::path::Path;

use ob_gh::PrListKind;
use ob_proto::state::State;
use ob_view::milestones::{FILE, Log, Source, between};
use serde_json::Value;

fn workspace_of(state: &State, repo: &str, branch: &str) -> Option<String> {
    let folder = repo.rsplit('/').next()?;
    state.workspaces.iter().find_map(|(ws, held)| {
        held.repos
            .iter()
            .any(|(name, claim)| {
                name.eq_ignore_ascii_case(folder) && claim.branch.as_deref() == Some(branch)
            })
            .then(|| ws.clone())
    })
}

pub(crate) fn record(meta: &Path, kind: PrListKind, old: &[Value], new: &[Value]) {
    let source = match kind {
        PrListKind::Prs => Source::Own,
        PrListKind::Reviews => Source::Reviews,
    };
    let found = between(source, old, new);
    if found.is_empty() {
        return;
    }
    let file = meta.join(FILE);
    let log: Log = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let state: Option<State> = std::fs::read_to_string(meta.join("state.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    let next = log.with(found, crate::watch_run::epoch_ms(), |repo, branch| {
        workspace_of(state.as_ref()?, repo, branch)
    });
    if let Err(err) = ob_fs::write_json(&file, &next) {
        tracing::warn!("milestones: could not store the log: {err}");
    }
}
