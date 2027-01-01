//! The removals in progress. It reads no other state: the facts come in as arguments.

use std::collections::HashMap;

use ob_gui_api::Card;

use super::still_leaving;

/// What asking to remove a workspace leads to.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Ask {
    Read,
    AlreadyLeaving,
    /// Another workspace's local work is still being read.
    Busy,
}

#[derive(Default)]
pub(super) struct Removals {
    reading: Option<String>,
    /// Each with the removal error its card showed when it was sent.
    leaving: HashMap<String, Option<String>>,
}

impl Removals {
    pub(super) fn ask(&mut self, ws: &str) -> Ask {
        if self.leaving.contains_key(ws) {
            return Ask::AlreadyLeaving;
        }
        if self.reading.is_some() {
            return Ask::Busy;
        }
        self.reading = Some(ws.to_owned());
        Ask::Read
    }

    pub(super) fn read_done(&mut self) {
        self.reading = None;
    }

    /// False when it is already leaving.
    pub(super) fn leave(&mut self, ws: &str, before: Option<String>) -> bool {
        if self.leaving.contains_key(ws) {
            return false;
        }
        self.leaving.insert(ws.to_owned(), before);
        true
    }

    pub(super) fn refused(&mut self, ws: &str) {
        self.leaving.remove(ws);
    }

    pub(super) fn prune(&mut self, listed: &[Card]) {
        self.leaving
            .retain(|ws, before| still_leaving(listed, ws, before));
    }

    pub(super) const fn leaving(&self) -> &HashMap<String, Option<String>> {
        &self.leaving
    }
}

#[cfg(test)]
mod tests {
    use super::{Ask, Removals};

    #[test]
    fn a_removal_is_read_once_at_a_time_and_never_resent() {
        let mut removals = Removals::default();

        assert_eq!(removals.ask("a"), Ask::Read);
        assert_eq!(removals.ask("b"), Ask::Busy);
        removals.read_done();
        assert!(removals.leave("a", None));
        assert!(!removals.leave("a", None));
        assert_eq!(removals.ask("a"), Ask::AlreadyLeaving);
        removals.refused("a");
        assert_eq!(removals.ask("a"), Ask::Read);
    }
}
