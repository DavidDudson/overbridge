//! A record built from the names a caller holds as text.

use ob_ids::{RepoName, WorkspaceName};

use crate::entry::{Outcome, Record};
use crate::store::Log;

/// What [`Log::note`] records: a [`Record`] whose names are still text. A name that is not valid is left out.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct Note<'a> {
    trigger: &'static str,
    action: &'static str,
    outcome: Outcome,
    ws: Option<&'a str>,
    repo: Option<&'a str>,
    target: Option<&'a str>,
    reason: &'a str,
}

impl<'a> Note<'a> {
    pub const fn new(
        (trigger, action): (&'static str, &'static str),
        outcome: Outcome,
        reason: &'a str,
    ) -> Self {
        Self {
            trigger,
            action,
            outcome,
            ws: None,
            repo: None,
            target: None,
            reason,
        }
    }

    /// Something was done.
    pub const fn done(what: (&'static str, &'static str), reason: &'a str) -> Self {
        Self::new(what, Outcome::Done, reason)
    }

    /// An attempt failed. It has its own retry window: a failure that repeats every pass is [`Note::idle`].
    pub const fn failed(what: (&'static str, &'static str), reason: &'a str) -> Self {
        Self::new(what, Outcome::Failed, reason)
    }

    /// Nothing was done, and the same pass will say so again. Keep `reason` free of times and counters.
    pub const fn idle(what: (&'static str, &'static str), reason: &'a str) -> Self {
        Self::new(what, Outcome::NoOp, reason)
    }

    pub const fn ws(mut self, ws: &'a str) -> Self {
        self.ws = Some(ws);
        self
    }

    pub const fn repo(mut self, repo: &'a str) -> Self {
        self.repo = Some(repo);
        self
    }

    pub const fn target(mut self, target: &'a str) -> Self {
        self.target = Some(target);
        self
    }
}

impl Log {
    pub fn note(&self, note: &Note<'_>) {
        let ws = note.ws.and_then(|name| name.parse::<WorkspaceName>().ok());
        let repo = note.repo.and_then(|name| name.parse::<RepoName>().ok());

        self.record(&Record {
            trigger: note.trigger,
            action: note.action,
            outcome: note.outcome,
            workspace: ws.as_ref(),
            repo: repo.as_ref(),
            target: note.target,
            reason: note.reason,
        });
    }
}
