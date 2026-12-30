//! Appends to `<meta>/milestones.json` what a fresh PR list read shows that the last one did not.

use std::collections::BTreeMap;
use std::path::Path;

use ob_gh::PrListKind;
use ob_proto::state::State;
use ob_view::milestones::{FILE, Log, Source, between};
use serde_json::Value;

use crate::watch_stacks::repo_slugs;

type Slugs = BTreeMap<String, Option<String>>;

fn workspace_of(
    state: &State,
    slugs: &Slugs,
    repo: &str,
    branch: &str,
    number: u64,
) -> Option<String> {
    let registered = |folder: &str| {
        slugs
            .get(folder)
            .and_then(Option::as_deref)
            .is_some_and(|slug| slug.eq_ignore_ascii_case(repo))
    };
    state.workspaces.iter().find_map(|(ws, held)| {
        held.repos
            .iter()
            .any(|(folder, claim)| {
                registered(folder)
                    && claim.branch.as_deref() == Some(branch)
                    && claim.pr.is_none_or(|pr| pr == number)
            })
            .then(|| ws.clone())
    })
}

/// The stored log; only a missing file is an empty one.
fn stored(file: &Path) -> std::io::Result<Log> {
    match std::fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).map_err(std::io::Error::from),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Log::default()),
        Err(err) => Err(err),
    }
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
    let log: Log = match stored(&file) {
        Ok(log) => log,
        Err(err) => {
            tracing::warn!("milestones: kept the unreadable log, dropping new events: {err}");
            return;
        }
    };
    let slugs = meta
        .parent()
        .and_then(|root| repo_slugs(root).ok())
        .unwrap_or_default();
    let state: Option<State> = std::fs::read_to_string(meta.join("state.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    let next = log.with(
        found,
        crate::watch_run::epoch_ms(),
        |repo, branch, number| workspace_of(state.as_ref()?, &slugs, repo, branch, number),
    );
    if let Err(err) = ob_fs::write_json(&file, &next) {
        tracing::warn!("milestones: could not store the log: {err}");
    }
}
