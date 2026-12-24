//! `proposalsModel`: the changes the agent proposed, waiting on the user's decision.
//!
//! Like the requests inbox this is the user's view. It carries the revision a decision is bound to, so what the user
//! decides is what the view showed.

use std::collections::BTreeMap;

use ob_proto::gui::{ProposalRow, Proposals};
use serde::Deserialize;

/// One stored proposal; a field beyond these is read past.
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
}

/// The inputs of `GET /view/proposals`: each workspace's stored proposals.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub batches: BTreeMap<String, Vec<Stored>>,
}

/// A proposal waits on the user while it is pending or was sent back with a change.
fn open(status: &str) -> bool {
    matches!(status, "pending" | "changed")
}

/// The open proposals, by workspace name and then number.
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
                })
        })
        .collect();

    rows.sort_by(|left, right| (&left.ws, left.id).cmp(&(&right.ws, right.id)));

    Proposals { rows }
}
