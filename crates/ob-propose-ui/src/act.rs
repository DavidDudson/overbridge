//! What each key of the review pane does to the tree and the batch (`src/change-proposal-act.ts`). Everything that touches the world
//! is injected, so the tests run it with a fake git, editor and agent pane.

use std::path::Path;

use ob_propose::{
    ApplyMode, Batch, ChangeProposal, Decision, ModelError, Status, decide, parse_patch,
    read_batch, update_batch,
};

use crate::ui::Action;

/// The world a decision reaches.
pub struct ActDeps<'deps> {
    pub meta: &'deps Path,
    pub ws: &'deps str,
    /// Runs the diff against the repo; the error message, or none.
    pub apply: &'deps dyn Fn(&Path, &str, ApplyMode) -> Option<String>,
    /// Opens the editor at the line and waits; the error message, or none. The pane's screen is given up while it runs.
    pub edit: &'deps dyn Fn(&Path, u64) -> Option<String>,
    pub alive: &'deps dyn Fn(u32) -> bool,
    /// Sends the text to the workspace agent; false when it could not.
    pub type_text: &'deps dyn Fn(&str) -> bool,
}

impl std::fmt::Debug for ActDeps<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("ActDeps")
            .field("ws", &self.ws)
            .finish_non_exhaustive()
    }
}

fn revise_message(id: u64, file: &str, note: &str) -> String {
    format!(
        "The user wants proposal {id} ({file}) changed: {note}. Revise it with the propose_update tool, then call propose_review again."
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

/// Records `decision`; a proposal the agent revised meanwhile is left alone and `undo` takes the applied diff back out.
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

/// Applies the diff unless the tree already holds it, and says how to take back what this call applied.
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

fn approve(deps: &ActDeps<'_>, proposal: &ChangeProposal) -> Option<Batch> {
    match apply_once(deps, proposal) {
        Ok(undo) => set(deps, proposal, &settled(Status::Approved, true), undo),
        Err(why) => set(deps, proposal, &pending(why, None), None),
    }
}

fn deny(deps: &ActDeps<'_>, proposal: &ChangeProposal) -> Option<Batch> {
    let error = if proposal.applied {
        (deps.apply)(Path::new(&proposal.dir), &proposal.diff, ApplyMode::Revert)
    } else {
        None
    };
    let undo = (proposal.applied && error.is_none()).then_some(ApplyMode::Apply);

    error.map_or_else(
        || set(deps, proposal, &settled(Status::Denied, false), undo),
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
    let waiting = read_batch(deps.meta, deps.ws)
        .waiter
        .is_some_and(|pid| (deps.alive)(pid));
    // a waiting review call returns the note itself; otherwise it is sent to the agent, and only then is it delivered
    let sent = !waiting && (deps.type_text)(&revise_message(proposal.id, &proposal.file, note));
    let decision = Decision {
        status: Status::Changed,
        note: Some(note.to_owned()),
        error: None,
        applied: None,
        reported: Some(sent),
    };

    set(deps, proposal, &decision, None)
}

/// Applies `action` to proposal `id` as it stands at revision `rev`; a proposal the agent revised meanwhile is left alone.
#[must_use]
pub fn act(deps: &ActDeps<'_>, id: u64, rev: u64, action: &Action) -> Option<Batch> {
    let batch = read_batch(deps.meta, deps.ws);
    let proposal = current(&batch, id, rev)?;

    match action {
        Action::Approve => approve(deps, proposal),
        Action::Deny => deny(deps, proposal),
        Action::Edit => edit(deps, proposal),
        Action::Change(note) => change(deps, proposal, note),
        Action::None | Action::Quit => None,
    }
}
