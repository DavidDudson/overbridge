//! Idempotency: the first request of a key runs, every later one gets its answer.

use std::collections::{HashMap, VecDeque};

use crate::Response;

/// How a key stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Another request of this key is running; the caller reports it as running under this id.
    Running(String),
    /// The key ran; this is the first answer.
    Done(Response),
}

/// What `begin` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Begin {
    /// A new key: run the action, then `finish` it.
    Fresh(String),
    /// A key seen before.
    Seen(Outcome),
}

/// The keys seen, oldest dropped past `capacity`.
#[derive(Debug)]
pub struct Ledger {
    capacity: usize,
    next: u64,
    order: VecDeque<String>,
    seen: HashMap<String, (String, Option<Response>)>,
}

impl Ledger {
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            next: 0,
            order: VecDeque::new(),
            seen: HashMap::new(),
        }
    }

    /// Claim `key`: a fresh one gets a run id, a known one gets what the first run holds.
    pub fn begin(&mut self, key: &str) -> Begin {
        if let Some((id, done)) = self.seen.get(key) {
            return Begin::Seen(
                done.clone()
                    .map_or_else(|| Outcome::Running(id.clone()), Outcome::Done),
            );
        }
        self.next = self.next.saturating_add(1);
        let id = format!("act-{}", self.next);
        self.seen.insert(key.to_owned(), (id.clone(), None));
        self.order.push_back(key.to_owned());
        // an entry still running is never forgotten: its repeat must not run the action again
        while self.order.len() > self.capacity {
            let Some(at) = self
                .order
                .iter()
                .position(|old| self.seen.get(old).is_none_or(|(_, done)| done.is_some()))
            else {
                break;
            };
            if let Some(old) = self.order.remove(at) {
                self.seen.remove(&old);
            }
        }
        Begin::Fresh(id)
    }

    /// Record the answer of `key`.
    pub fn finish(&mut self, key: &str, response: Response) {
        if let Some(entry) = self.seen.get_mut(key) {
            entry.1 = Some(response);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Status;
    use pretty_assertions::assert_eq;

    fn ok(id: &str) -> Response {
        Response {
            id: id.to_owned(),
            status: Status::Ok,
            output: String::new(),
            error: String::new(),
        }
    }

    #[test]
    fn a_repeated_key_gets_the_first_answer_and_never_runs_twice() {
        let mut ledger = Ledger::new(8);
        assert_eq!(ledger.begin("k"), Begin::Fresh("act-1".to_owned()));
        assert_eq!(
            ledger.begin("k"),
            Begin::Seen(Outcome::Running("act-1".to_owned()))
        );
        ledger.finish("k", ok("act-1"));
        assert_eq!(ledger.begin("k"), Begin::Seen(Outcome::Done(ok("act-1"))));
        assert_eq!(ledger.begin("other"), Begin::Fresh("act-2".to_owned()));
    }

    #[test]
    fn the_oldest_finished_key_is_forgotten_past_capacity() {
        let mut ledger = Ledger::new(1);
        ledger.begin("a");
        ledger.finish("a", ok("act-1"));
        ledger.begin("b");
        assert_eq!(ledger.begin("a"), Begin::Fresh("act-3".to_owned()));
    }

    #[test]
    fn a_running_key_is_never_forgotten() {
        let mut ledger = Ledger::new(1);
        ledger.begin("a");
        ledger.begin("b");
        assert_eq!(
            ledger.begin("a"),
            Begin::Seen(Outcome::Running("act-1".to_owned()))
        );
    }
}
