//! A record built from the names a caller holds as text.

use crate::entry::Outcome;

/// What [`crate::Log::note`] records: a [`crate::Record`] whose names are still text. A name that is not valid is left out.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct Note<'a> {
    pub(crate) trigger: &'static str,
    pub(crate) action: &'static str,
    pub(crate) outcome: Outcome,
    pub(crate) ws: Option<&'a str>,
    pub(crate) repo: Option<&'a str>,
    pub(crate) target: Option<&'a str>,
    pub(crate) reason: &'a str,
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
