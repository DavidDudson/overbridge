//! The pure model: the batch, its transitions and the result (`src/change-proposal.ts`).

use serde::Serialize;
use thiserror::Error;

use crate::classify::Kind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pending,
    Approved,
    Denied,
    Changed,
    Edited,
}

impl Status {
    /// The word stored and shown.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Denied => "denied",
            Self::Changed => "changed",
            Self::Edited => "edited",
        }
    }

    #[must_use]
    pub fn parse_word(word: &str) -> Option<Self> {
        [
            Self::Pending,
            Self::Approved,
            Self::Denied,
            Self::Changed,
            Self::Edited,
        ]
        .into_iter()
        .find(|status| status.word() == word)
    }
}

/// One change waiting for the user. Fields are in the order TypeScript writes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangeProposal {
    pub dir: String,
    pub file: String,
    pub kind: Kind,
    pub why: String,
    pub diff: String,
    pub applied: bool,
    pub id: u64,
    pub status: Status,
    pub rev: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reported: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ChangeProposal {
    #[must_use]
    pub const fn is_open(&self) -> bool {
        matches!(self.status, Status::Pending | Status::Changed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Batch {
    #[serde(rename = "v")]
    pub version: u8,
    #[serde(rename = "nextId")]
    pub next_id: u64,
    pub proposals: Vec<ChangeProposal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiter: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui: Option<u32>,
}

impl Batch {
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            version: 1,
            next_id: 1,
            proposals: Vec::new(),
            waiter: None,
            ui: None,
        }
    }

    /// Nothing is left for the user or the agent to do.
    #[must_use]
    pub fn is_done(&self) -> bool {
        !self.proposals.iter().any(ChangeProposal::is_open)
    }

    /// A waiting `propose review` call has something to return: every proposal decided, or a note the agent has not seen.
    #[must_use]
    pub fn ready_to_return(&self) -> bool {
        !self.proposals.is_empty() && (self.is_done() || !self.unreported().is_empty())
    }

    /// Notes the agent has not seen yet.
    #[must_use]
    pub fn unreported(&self) -> Vec<&ChangeProposal> {
        self.proposals
            .iter()
            .filter(|proposal| {
                proposal.status == Status::Changed && proposal.reported != Some(true)
            })
            .collect()
    }

    /// The first pending proposal after `after`, wrapping round to the first.
    #[must_use]
    pub fn next_pending(&self, after: u64) -> Option<&ChangeProposal> {
        let mut pending = self
            .proposals
            .iter()
            .filter(|proposal| proposal.status == Status::Pending);
        let first = pending.next();

        std::iter::once(first)
            .flatten()
            .chain(pending)
            .find(|proposal| proposal.id > after)
            .or(first)
    }

    /// The notes of the changed proposals are delivered.
    pub fn mark_reported(&mut self) {
        for proposal in &mut self.proposals {
            if proposal.status == Status::Changed {
                proposal.reported = Some(true);
            }
        }
    }

    fn ids(&self, status: Status) -> Vec<u64> {
        self.proposals
            .iter()
            .filter(|proposal| proposal.status == status)
            .map(|proposal| proposal.id)
            .collect()
    }
}

/// The fields of a proposal being added.
#[derive(Debug, Clone)]
pub struct NewProposal {
    pub dir: String,
    pub file: String,
    pub kind: Kind,
    pub why: String,
    pub diff: String,
    pub applied: bool,
}

/// A batch whose proposals are all decided starts over when the next one is added, so the numbers restart; the open review pane and waiting call stay known.
#[must_use]
pub fn add(batch: &Batch, items: Vec<NewProposal>) -> (Batch, Vec<u64>) {
    let mut base = if !batch.proposals.is_empty() && batch.is_done() {
        Batch {
            waiter: batch.waiter,
            ui: batch.ui,
            ..Batch::empty()
        }
    } else {
        batch.clone()
    };
    let mut ids = Vec::new();

    for item in items {
        let id = base.next_id;

        base.next_id = id.saturating_add(1);
        ids.push(id);
        base.proposals.push(ChangeProposal {
            dir: item.dir,
            file: item.file,
            kind: item.kind,
            why: item.why,
            diff: item.diff,
            applied: item.applied,
            id,
            status: Status::Pending,
            rev: 0,
            note: None,
            reported: None,
            error: None,
        });
    }

    (base, ids)
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ModelError {
    #[error("no proposal {id} (have {have})")]
    NoProposal { id: u64, have: String },
    #[error("proposal {id} is {status}: only a pending or changed proposal can be revised")]
    NotRevisable { id: u64, status: &'static str },
}

fn map_one(
    batch: &Batch,
    id: u64,
    change: impl Fn(&ChangeProposal) -> Result<ChangeProposal, ModelError>,
) -> Result<Batch, ModelError> {
    if !batch.proposals.iter().any(|proposal| proposal.id == id) {
        let have = batch
            .proposals
            .iter()
            .map(|proposal| proposal.id.to_string())
            .collect::<Vec<_>>()
            .join(", ");

        return Err(ModelError::NoProposal {
            id,
            have: if have.is_empty() {
                "none".to_owned()
            } else {
                have
            },
        });
    }

    let proposals = batch
        .proposals
        .iter()
        .map(|proposal| {
            if proposal.id == id {
                change(proposal)
            } else {
                Ok(proposal.clone())
            }
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(Batch {
        proposals,
        ..batch.clone()
    })
}

/// The agent's revised diff for a proposal the user asked to change: pending again.
///
/// # Errors
///
/// No such proposal, or one already decided.
pub fn revise(batch: &Batch, id: u64, diff: &str, why: Option<&str>) -> Result<Batch, ModelError> {
    map_one(batch, id, |proposal| {
        if !matches!(proposal.status, Status::Changed | Status::Pending) {
            return Err(ModelError::NotRevisable {
                id,
                status: proposal.status.word(),
            });
        }

        Ok(ChangeProposal {
            diff: diff.to_owned(),
            why: why.map_or_else(|| proposal.why.clone(), str::to_owned),
            status: Status::Pending,
            rev: proposal.rev.saturating_add(1),
            note: None,
            reported: None,
            error: None,
            ..proposal.clone()
        })
    })
}

/// What the user did. A failure (`error`) leaves the proposal pending.
#[derive(Debug, Clone)]
pub struct Decision {
    pub status: Status,
    pub note: Option<String>,
    pub error: Option<String>,
    pub applied: Option<bool>,
    pub reported: Option<bool>,
}

/// Records `decision` on proposal `id`.
///
/// A proposal that is not pending is already settled: it is returned as it is, so a second decision (the GUI and the TUI
/// answering at once) cannot undo the first and the caller reads the settled status from the batch.
///
/// # Errors
///
/// No such proposal.
pub fn decide(batch: &Batch, id: u64, decision: &Decision) -> Result<Batch, ModelError> {
    map_one(batch, id, |proposal| {
        if proposal.status != Status::Pending {
            return Ok(proposal.clone());
        }
        let failed = decision.error.as_deref().filter(|text| !text.is_empty());
        let mut next = ChangeProposal {
            status: if failed.is_some() {
                Status::Pending
            } else {
                decision.status
            },
            applied: decision.applied.unwrap_or(proposal.applied),
            error: None,
            ..proposal.clone()
        };

        if decision.note.is_some() {
            next.note.clone_from(&decision.note);
        }

        if decision.reported.is_some() {
            next.reported = decision.reported;
        }

        next.error = failed.map(str::to_owned);

        Ok(next)
    })
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ChangedNote {
    pub id: u64,
    pub file: String,
    pub note: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct CommitDir {
    pub dir: String,
    pub files: Vec<String>,
}

/// The structured result a `propose review` call returns, and `propose status`.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub done: bool,
    pub total: usize,
    pub approved: Vec<u64>,
    pub denied: Vec<u64>,
    pub changed: Vec<ChangedNote>,
    pub edited: Vec<u64>,
    pub pending: Vec<u64>,
    pub commit: Vec<CommitDir>,
    pub summary: String,
}

#[must_use]
pub fn result_of(batch: &Batch) -> Outcome {
    let approved = batch.ids(Status::Approved);
    let denied = batch.ids(Status::Denied);
    let edited = batch.ids(Status::Edited);
    let pending = batch.ids(Status::Pending);
    let changed: Vec<ChangedNote> = batch
        .proposals
        .iter()
        .filter(|proposal| proposal.status == Status::Changed)
        .map(|proposal| ChangedNote {
            id: proposal.id,
            file: proposal.file.clone(),
            note: proposal.note.clone().unwrap_or_default(),
        })
        .collect();
    let kept: Vec<&ChangeProposal> = batch
        .proposals
        .iter()
        .filter(|proposal| matches!(proposal.status, Status::Approved | Status::Edited))
        .collect();
    let mut commit: Vec<CommitDir> = Vec::new();

    for proposal in &kept {
        let at = commit
            .iter()
            .position(|entry_dir| entry_dir.dir == proposal.dir);
        let entry = if let Some(found) = at {
            commit.get_mut(found)
        } else {
            commit.push(CommitDir {
                dir: proposal.dir.clone(),
                files: Vec::new(),
            });
            commit.last_mut()
        };

        if let Some(entry) = entry.filter(|entry_dir| !entry_dir.files.contains(&proposal.file)) {
            entry.files.push(proposal.file.clone());
        }
    }

    let summary = format!(
        "{} proposals: {} approved, {} edited, {} denied, {} to revise, {} pending",
        batch.proposals.len(),
        approved.len(),
        edited.len(),
        denied.len(),
        changed.len(),
        pending.len()
    );

    Outcome {
        ok: true,
        done: batch.is_done(),
        total: batch.proposals.len(),
        approved,
        denied,
        changed,
        edited,
        pending,
        commit,
        summary,
    }
}
