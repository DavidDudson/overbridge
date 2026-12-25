//! The proposals view: the user's view of agent changes waiting on a decision.
//!
//! Carries the revision a decision binds to, so the user decides on what was shown.

use std::collections::BTreeMap;

use ob_proto::gui::{ProposalRow, Proposals};
use serde::Deserialize;

/// Extra fields are ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct Stored {
    pub id: u64,
    pub rev: u64,
    #[serde(default)]
    pub dir: Option<String>,
    pub file: String,
    pub kind: String,
    pub why: String,
    pub diff: String,
    pub status: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub applied: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub batches: BTreeMap<String, Vec<Stored>>,
}

/// Waits on the user: pending, or sent back with a change.
fn open(status: &str) -> bool {
    matches!(status, "pending" | "changed")
}

/// The open proposals, by workspace name, then number.
#[must_use]
pub fn proposals(input: Input) -> Proposals {
    let mut rows: Vec<ProposalRow> = input
        .batches
        .into_iter()
        .flat_map(|(ws, stored)| {
            stored
                .into_iter()
                .filter(|proposal| open(&proposal.status))
                .map(move |proposal| ProposalRow {
                    ws: ws.clone(),
                    id: proposal.id,
                    rev: proposal.rev,
                    dir: proposal.dir,
                    file: proposal.file,
                    kind: proposal.kind,
                    why: proposal.why,
                    diff: proposal.diff,
                    status: proposal.status,
                    note: proposal.note,
                    applied: proposal.applied,
                    error: proposal.error,
                })
        })
        .collect();

    rows.sort_by(|left, right| (&left.ws, left.id).cmp(&(&right.ws, right.id)));

    Proposals { rows }
}
