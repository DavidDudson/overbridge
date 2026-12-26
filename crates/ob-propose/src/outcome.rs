//! The batch's part of the workspace's outcome record, taken on every change so a cleared batch loses nothing.
//! Best effort.

use std::path::{Component, Path};
use std::time::{SystemTime, UNIX_EPOCH};

use ob_fs::outcome::{self, Proposal, clipped};
use ob_shellview::holds_secret;

use crate::model::{Batch, ChangeProposal, Status};

const WITHDRAWN: &str = "withdrawn";

/// The repo whose worktree in `ws` holds `dir`.
fn repo_of<'dir>(meta: &Path, ws: &str, dir: &'dir str) -> Option<&'dir str> {
    let tree = meta.parent()?.join(ws);

    match Path::new(dir)
        .strip_prefix(tree)
        .ok()?
        .components()
        .next()?
    {
        Component::Normal(name) => name.to_str(),
        Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => {
            None
        }
    }
}

fn safe(text: &str) -> String {
    if holds_secret(text) {
        "[redacted]".to_owned()
    } else {
        clipped(text)
    }
}

fn entry(proposal: &ChangeProposal, decision: &str) -> Proposal {
    Proposal {
        id: proposal.id,
        kind: proposal.kind.word().to_owned(),
        file: safe(&proposal.file),
        why: safe(&proposal.why),
        decision: decision.to_owned(),
    }
}

/// Record what `after` holds, and as withdrawn what left `before` undecided.
pub(crate) fn keep(meta: &Path, ws: &str, before: &Batch, after: &Batch) {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default();
    let withdrawn = before.proposals.iter().filter(|old| {
        old.status == Status::Pending && !after.proposals.iter().any(|next| next.id == old.id)
    });
    let found = after
        .proposals
        .iter()
        .filter(|next| !before.proposals.contains(next))
        .map(|proposal| (proposal, proposal.status.word()))
        .chain(withdrawn.map(|proposal| (proposal, WITHDRAWN)));

    for (proposal, decision) in found {
        if let Some(repo) = repo_of(meta, ws, &proposal.dir) {
            drop(outcome::proposal(
                meta,
                ws,
                repo,
                at,
                &entry(proposal, decision),
            ));
        }
    }
}
