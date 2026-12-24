//! Idempotency: the first request of a key runs, every later one gets its answer.

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::{Response, Status};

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

/// One key as it is kept on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub key: String,
    pub id: String,
    /// The first answer; none while the key is running.
    pub done: Option<Response>,
}

/// The whole ledger as it is kept on disk, oldest key first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub next: u64,
    pub entries: Vec<Entry>,
}

/// What a key that was running when the daemon stopped answers: it may have run, so it is never run again.
fn interrupted(id: &str) -> Response {
    Response {
        id: id.to_owned(),
        status: Status::Failed,
        output: String::new(),
        error: "the daemon stopped while this action ran. It may have run".to_owned(),
    }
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

    /// The ledger as it stands, to keep on disk.
    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            next: self.next,
            entries: self
                .order
                .iter()
                .filter_map(|key| {
                    self.seen.get(key).map(|(id, done)| Entry {
                        key: key.clone(),
                        id: id.clone(),
                        done: done.clone(),
                    })
                })
                .collect(),
        }
    }

    /// A ledger holding what `snapshot` kept. A key that was still running stays refused for a rerun, answered as failed.
    #[must_use]
    pub fn restore(capacity: usize, snapshot: Snapshot) -> Self {
        let mut ledger = Self::new(capacity);
        ledger.next = snapshot.next;
        for entry in snapshot.entries {
            let done = entry.done.unwrap_or_else(|| interrupted(&entry.id));
            ledger.order.push_back(entry.key.clone());
            ledger.seen.insert(entry.key, (entry.id, Some(done)));
        }
        while ledger.order.len() > ledger.capacity {
            if let Some(old) = ledger.order.pop_front() {
                ledger.seen.remove(&old);
            }
        }
        ledger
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
    fn a_restored_ledger_answers_like_the_one_it_came_from_and_numbers_on() {
        let mut first = Ledger::new(8);
        first.begin("done");
        first.finish("done", ok("act-1"));
        first.begin("mid-run");
        let kept = serde_json::to_string(&first.snapshot()).unwrap();

        let mut again = Ledger::restore(8, serde_json::from_str(&kept).unwrap());

        assert_eq!(again.begin("done"), Begin::Seen(Outcome::Done(ok("act-1"))));
        let Begin::Seen(Outcome::Done(lost)) = again.begin("mid-run") else {
            panic!("a key that was running is answered, never run again");
        };
        assert_eq!((lost.id.as_str(), lost.status), ("act-2", Status::Failed));
        assert_eq!(again.begin("new"), Begin::Fresh("act-3".to_owned()));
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
