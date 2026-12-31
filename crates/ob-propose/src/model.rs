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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
/// Field order is the stored JSON order.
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<ReplyTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReplyTarget {
    pub thread: String,
    pub body: String,
    pub seen: Vec<(String, String)>,
    /// The draft holds its PR's merge until the user decides.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub holds: bool,
}

#[derive(Debug, Clone)]
pub struct NewReply {
    pub thread: String,
    pub place: String,
    pub comments: Vec<(String, String)>,
    pub body: String,
    pub why: String,
    pub holds: bool,
}

fn added_lines(body: &str) -> impl Iterator<Item = String> + '_ {
    body.split('\n').map(|line| format!("+{line}"))
}

fn reply_diff(new: &NewReply) -> String {
    let quoted = new.comments.iter().flat_map(|(author, text)| {
        std::iter::once(format!(" {author} wrote:")).chain(
            text.split('\n')
                .map(|line| format!("   {}", line.trim_end_matches('\r'))),
        )
    });

    std::iter::once(format!("@@ {} @@", new.place))
        .chain(quoted)
        .chain(added_lines(&new.body))
        .collect::<Vec<_>>()
        .join("\n")
}

#[must_use]
pub fn add_reply(batch: &Batch, new: NewReply) -> (Batch, u64) {
    let item = NewProposal {
        dir: String::new(),
        file: new.place.clone(),
        kind: Kind::Reply,
        why: new.why.clone(),
        diff: reply_diff(&new),
        applied: false,
    };
    let (mut next, ids) = add(batch, vec![item]);
    let id = ids.first().copied().unwrap_or_default();

    if let Some(added) = next.proposals.iter_mut().find(|proposal| proposal.id == id) {
        added.reply = Some(ReplyTarget {
            thread: new.thread,
            body: new.body,
            seen: new.comments,
            holds: new.holds,
        });
    }

    (next, id)
}

#[must_use]
pub fn rewrite_reply(batch: &Batch, id: u64, body: &str) -> Option<Batch> {
    let target = batch.proposals.iter().position(|proposal| {
        proposal.id == id && proposal.status == Status::Pending && proposal.reply.is_some()
    })?;
    let mut next = batch.clone();

    if let Some(proposal) = next.proposals.get_mut(target) {
        proposal.diff = proposal
            .diff
            .split('\n')
            .filter(|line| !line.starts_with('+'))
            .map(str::to_owned)
            .chain(added_lines(body))
            .collect::<Vec<_>>()
            .join("\n");
        proposal.rev = proposal.rev.saturating_add(1);
        proposal.error = None;

        if let Some(reply) = proposal.reply.as_mut() {
            body.clone_into(&mut reply.body);
        }
    }

    Some(next)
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
}

impl Batch {
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            version: 1,
            next_id: 1,
            proposals: Vec::new(),
            waiter: None,
        }
    }

    #[must_use]
    /// Nothing is left for the user or the agent to do.
    pub fn is_done(&self) -> bool {
        !self.proposals.iter().any(ChangeProposal::is_open)
    }

    /// A waiting `propose review` has something to return: every proposal decided, or a note the agent has not seen.
    #[must_use]
    pub fn ready_to_return(&self) -> bool {
        !self.proposals.is_empty() && (self.is_done() || !self.unreported().is_empty())
    }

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

    /// Marks the changed proposals' notes delivered.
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

#[derive(Debug, Clone)]
pub struct NewProposal {
    pub dir: String,
    pub file: String,
    pub kind: Kind,
    pub why: String,
    pub diff: String,
    pub applied: bool,
}

/// A fully decided batch starts over, but the numbers carry on (a view may still show an old one) and the waiting call
/// stays known.
#[must_use]
pub fn add(batch: &Batch, items: Vec<NewProposal>) -> (Batch, Vec<u64>) {
    let mut base = if !batch.proposals.is_empty() && batch.is_done() {
        Batch {
            next_id: batch.next_id,
            waiter: batch.waiter,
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
            reply: None,
        });
    }

    (base, ids)
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ModelError {
    #[error("no proposal {id} (have {have})")]
    NoProposal { id: u64, have: String },
    #[error("proposal {id} is a reply: withdraw it and submit a new one with propose reply")]
    ReplyNotRevisable { id: u64 },
    #[error("proposal {id} is {status}. Only a pending or changed proposal can be revised")]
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
/// No such proposal, or one already decided.
pub fn revise(batch: &Batch, id: u64, diff: &str, why: Option<&str>) -> Result<Batch, ModelError> {
    map_one(batch, id, |proposal| {
        if proposal.reply.is_some() {
            return Err(ModelError::ReplyNotRevisable { id });
        }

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

/// A failure (`error`) leaves the proposal pending.
#[derive(Debug, Clone)]
pub struct Decision {
    pub status: Status,
    pub note: Option<String>,
    pub error: Option<String>,
    pub applied: Option<bool>,
    pub reported: Option<bool>,
}

/// A settled proposal is returned as is, so a second decision (GUI and TUI at once) cannot undo the first.
///
/// # Errors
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

#[derive(Debug, Serialize, PartialEq, Eq)]
/// The result of `propose review` and `propose status`.
pub struct Outcome {
    pub ok: bool,
    pub done: bool,
    pub total: usize,
    pub approved: Vec<u64>,
    pub denied: Vec<u64>,
    pub changed: Vec<ChangedNote>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<ChangedNote>,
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
    let with_note = |wanted: &[Status]| -> Vec<ChangedNote> {
        batch
            .proposals
            .iter()
            .filter(|proposal| wanted.contains(&proposal.status))
            .filter_map(|proposal| {
                Some(ChangedNote {
                    id: proposal.id,
                    file: proposal.file.clone(),
                    note: proposal.note.clone()?,
                })
            })
            .collect()
    };
    let changed = with_note(&[Status::Changed]);
    let notes = with_note(&[Status::Approved, Status::Denied]);
    let kept: Vec<&ChangeProposal> = batch
        .proposals
        .iter()
        .filter(|proposal| matches!(proposal.status, Status::Approved | Status::Edited))
        .filter(|proposal| proposal.reply.is_none())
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
        notes,
        edited,
        pending,
        commit,
        summary,
    }
}
