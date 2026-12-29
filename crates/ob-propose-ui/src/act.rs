use std::path::Path;

use ob_propose::{
    ApplyMode, Batch, ChangeProposal, Decision, ModelError, ReplyTarget, Status, decide,
    parse_patch, read_batch, rewrite_reply, update_batch,
};

/// What the user does with a proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Approve,
    Deny,
    Edit,
    Change(String),
    Rewrite(String),
}

pub struct ActDeps<'deps> {
    pub meta: &'deps Path,
    pub ws: &'deps str,
    /// Applies the diff; returns the error message.
    pub apply: &'deps dyn Fn(&Path, &str, ApplyMode) -> Option<String>,
    /// Opens the editor at the line and waits; returns the error message.
    pub edit: &'deps dyn Fn(&Path, u64) -> Option<String>,
    pub alive: &'deps dyn Fn(u32) -> bool,
    /// False when it could not.
    pub type_text: &'deps dyn Fn(&str) -> bool,
    pub send: &'deps dyn Fn(&ReplyTarget) -> Option<String>,
}

impl std::fmt::Debug for ActDeps<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("ActDeps")
            .field("ws", &self.ws)
            .finish_non_exhaustive()
    }
}

fn revise_message(id: u64, file: &str, note: &str, is_reply: bool) -> String {
    if is_reply {
        return format!(
            "The user wants reply proposal {id} ({file}) changed: {note}. Withdraw it with propose_withdraw, submit a new one with propose_reply, then call propose_review again."
        );
    }

    format!(
        "The user wants proposal {id} ({file}) changed: {note}. Revise it with the propose_update tool, then call propose_review again."
    )
}

fn noted_message(status: Status, id: u64, file: &str, note: &str) -> String {
    format!(
        "The user {} proposal {id} ({file}) with notes: {note}.",
        status.word()
    )
}

const fn pending(error: String, applied: Option<bool>) -> Decision {
    Decision {
        status: Status::Pending,
        note: None,
        error: Some(error),
        applied,
        reported: None,
    }
}

const fn settled(status: Status, applied: bool) -> Decision {
    Decision {
        status,
        note: None,
        error: None,
        applied: Some(applied),
        reported: None,
    }
}

fn current(batch: &Batch, id: u64, rev: u64) -> Option<&ChangeProposal> {
    batch.proposals.iter().find(|proposal| {
        proposal.id == id && proposal.rev == rev && proposal.status == Status::Pending
    })
}

/// A proposal revised meanwhile is left alone and `undo` takes the applied diff back out.
fn set(
    deps: &ActDeps<'_>,
    proposal: &ChangeProposal,
    decision: &Decision,
    undo: Option<ApplyMode>,
) -> Option<Batch> {
    let mut stale = false;
    let stored = update_batch::<ModelError>(deps.meta, deps.ws, |batch| {
        stale = current(&batch, proposal.id, proposal.rev).is_none();

        if stale {
            Ok(batch)
        } else {
            decide(&batch, proposal.id, decision)
        }
    });

    if stale && let Some(mode) = undo {
        drop((deps.apply)(Path::new(&proposal.dir), &proposal.diff, mode));
    }

    stored.ok()
}

/// Skips a diff the tree already holds; returns how to take back what this call applied.
fn apply_once(deps: &ActDeps<'_>, proposal: &ChangeProposal) -> Result<Option<ApplyMode>, String> {
    if proposal.applied {
        return Ok(None);
    }

    let dir = Path::new(&proposal.dir);

    let run = |mode| (deps.apply)(dir, &proposal.diff, mode);

    if run(ApplyMode::Exact).is_none() {
        return Ok(Some(ApplyMode::Revert));
    }

    // before the loose retry, which can add a change the file already holds a second time
    if run(ApplyMode::Held).is_none() {
        return Ok(None);
    }

    run(ApplyMode::Apply).map_or(Ok(Some(ApplyMode::Revert)), Err)
}

fn post(
    deps: &ActDeps<'_>,
    proposal: &ChangeProposal,
    reply: &ReplyTarget,
    note: Option<&str>,
) -> Option<Batch> {
    let decision = (deps.send)(reply).map_or_else(
        || Decision {
            note: note.map(str::to_owned),
            ..settled(Status::Approved, false)
        },
        |why| pending(why, None),
    );

    set(deps, proposal, &decision, None)
}

fn rewrite(deps: &ActDeps<'_>, proposal: &ChangeProposal, body: &str) -> Option<Batch> {
    let body = body.replace('\r', "");
    let body = body.trim();

    if body.is_empty() {
        return None;
    }

    update_batch::<ModelError>(deps.meta, deps.ws, |batch| {
        Ok(current(&batch, proposal.id, proposal.rev)
            .and_then(|_| rewrite_reply(&batch, proposal.id, body))
            .unwrap_or(batch))
    })
    .ok()
}

fn approve(deps: &ActDeps<'_>, proposal: &ChangeProposal, note: Option<&str>) -> Option<Batch> {
    if let Some(reply) = &proposal.reply {
        return post(deps, proposal, reply, note);
    }

    match apply_once(deps, proposal) {
        Ok(undo) => {
            let decision = Decision {
                note: note.map(str::to_owned),
                ..settled(Status::Approved, true)
            };
            set(deps, proposal, &decision, undo)
        }
        Err(why) => set(deps, proposal, &pending(why, None), None),
    }
}

fn deny(deps: &ActDeps<'_>, proposal: &ChangeProposal, note: Option<&str>) -> Option<Batch> {
    let error = if proposal.applied {
        (deps.apply)(Path::new(&proposal.dir), &proposal.diff, ApplyMode::Revert)
    } else {
        None
    };
    let undo = (proposal.applied && error.is_none()).then_some(ApplyMode::Apply);

    error.map_or_else(
        || {
            let decision = Decision {
                note: note.map(str::to_owned),
                ..settled(Status::Denied, false)
            };
            set(deps, proposal, &decision, undo)
        },
        |text| set(deps, proposal, &pending(text, None), None),
    )
}

fn edit(deps: &ActDeps<'_>, proposal: &ChangeProposal) -> Option<Batch> {
    let parsed = match parse_patch(&proposal.diff) {
        Ok(parsed) => parsed,
        Err(error) => return set(deps, proposal, &pending(error.to_string(), None), None),
    };
    let undo = match apply_once(deps, proposal) {
        Ok(undo) => undo,
        Err(why) => return set(deps, proposal, &pending(why, None), None),
    };

    let edited = (deps.edit)(
        &Path::new(&proposal.dir).join(&proposal.file),
        parsed.first_change,
    );

    edited.map_or_else(
        || set(deps, proposal, &settled(Status::Edited, true), undo),
        |text| set(deps, proposal, &pending(text, undo.map(|_| true)), undo),
    )
}

fn change(deps: &ActDeps<'_>, proposal: &ChangeProposal, note: &str) -> Option<Batch> {
    let waiting = waiting(deps);
    // a waiting review call returns the note itself; otherwise it is delivered only once sent to the agent
    let message = revise_message(proposal.id, &proposal.file, note, proposal.reply.is_some());
    let sent = !waiting && (deps.type_text)(&message);
    let decision = Decision {
        status: Status::Changed,
        note: Some(note.to_owned()),
        error: None,
        applied: None,
        reported: Some(sent),
    };

    set(deps, proposal, &decision, None)
}

fn tell(
    deps: &ActDeps<'_>,
    batch: Option<Batch>,
    shown: &ChangeProposal,
    note: Option<&str>,
) -> Option<Batch> {
    let decided = batch.as_ref().and_then(|batch| {
        batch.proposals.iter().find(|proposal| {
            proposal.id == shown.id
                && proposal.rev == shown.rev
                && proposal.status != Status::Pending
        })
    });
    if let (Some(proposal), Some(note)) = (decided, note) {
        (deps.type_text)(&noted_message(
            proposal.status,
            shown.id,
            &proposal.file,
            note,
        ));
    }

    batch
}

/// A proposal revised past `rev` is left alone.
#[must_use]
pub fn act(deps: &ActDeps<'_>, id: u64, rev: u64, action: &Action) -> Option<Batch> {
    act_noted(deps, id, rev, action, None)
}

fn waiting(deps: &ActDeps<'_>) -> bool {
    read_batch(deps.meta, deps.ws)
        .waiter
        .is_some_and(|pid| (deps.alive)(pid))
}

pub(crate) fn act_noted(
    deps: &ActDeps<'_>,
    id: u64,
    rev: u64,
    action: &Action,
    note: Option<&str>,
) -> Option<Batch> {
    let unheard = note.filter(|_| !waiting(deps));
    let batch = read_batch(deps.meta, deps.ws);
    let proposal = current(&batch, id, rev)?;

    match action {
        Action::Approve => tell(deps, approve(deps, proposal, note), proposal, unheard),
        Action::Deny => tell(deps, deny(deps, proposal, note), proposal, unheard),
        Action::Edit if proposal.reply.is_some() => None,
        Action::Edit => edit(deps, proposal),
        Action::Rewrite(body) => rewrite(deps, proposal, body),
        Action::Change(note) => change(deps, proposal, note),
    }
}
