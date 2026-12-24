//! The pool of servers one daemon owns (start on demand, bound, reap, answer), over a process port.
//!
//! [`Host`] knows nothing about processes or clocks: a [`Spawner`] starts servers and a [`Server`] is one conversation
//! (real ones wrap [`crate::Client`]; tests use fakes). One lock guards the pool, so a call that has to start a server
//! holds the others for at most `start-wait`.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::client::{Client, ClientError, Report};
use crate::config::LspSection;
use crate::policy::{Admission, Candidate, Key, Retry, Supervisor, admit, is_idle};
use crate::ready::Readiness;

pub trait Talk: Send {
    /// # Errors
    /// [`ClientError::Timeout`] past `deadline`; another error when the server fails or exits.
    fn ready_within(&mut self, deadline: Duration) -> Result<Duration, ClientError>;
    /// # Errors
    /// Any [`ClientError`] from the exchange.
    fn call(
        &mut self,
        method: &str,
        params: &Value,
        deadline: Duration,
    ) -> Result<Value, ClientError>;
    /// # Errors
    /// [`ClientError::Write`] when the server is gone.
    fn tell(&mut self, method: &str, params: &Value) -> Result<(), ClientError>;
    /// Gives the last list when none came in time; a talker that cannot hear diagnostics has none.
    ///
    /// # Errors
    /// [`ClientError::Exited`] when the server is gone.
    fn published(
        &mut self,
        _uri: &str,
        _since: Instant,
        _wait: Duration,
    ) -> Result<Option<Report>, ClientError> {
        Ok(None)
    }
}

pub trait Server: Talk {
    fn state(&self) -> Readiness;
    fn running(&mut self) -> bool;
    fn process_id(&self) -> u32;
    fn stop(self: Box<Self>, deadline: Duration);
}

pub trait Spawner: Send {
    /// The daemon's pressure rules.
    fn may_start(&self) -> bool;
    /// Also does the handshake.
    ///
    /// # Errors
    /// [`ClientError::Spawn`] when the program cannot start, or any error of the handshake.
    fn spawn(&self, key: &Key, section: &LspSection) -> Result<Box<dyn Server>, ClientError>;
    /// Bytes, including the children.
    fn rss(&self, pid: u32) -> Option<u64>;
}

impl Talk for Client {
    fn ready_within(&mut self, deadline: Duration) -> Result<Duration, ClientError> {
        Self::wait_ready(self, deadline)
    }
    fn call(
        &mut self,
        method: &str,
        params: &Value,
        deadline: Duration,
    ) -> Result<Value, ClientError> {
        Self::request(self, method, params, deadline)
    }
    fn tell(&mut self, method: &str, params: &Value) -> Result<(), ClientError> {
        Self::notify(self, method, params)
    }
    fn published(
        &mut self,
        uri: &str,
        since: Instant,
        wait: Duration,
    ) -> Result<Option<Report>, ClientError> {
        self.fresh_diagnostics(uri, since, wait)
    }
}

impl Server for Client {
    fn state(&self) -> Readiness {
        Self::readiness(self)
    }
    fn running(&mut self) -> bool {
        Self::alive(self)
    }
    fn process_id(&self) -> u32 {
        Self::pid(self)
    }
    fn stop(self: Box<Self>, deadline: Duration) {
        Self::shutdown(*self, deadline);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    /// `file://`.
    pub uri: String,
    /// As the protocol wants it (`rust`, `typescript`).
    pub language_id: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub key: &'a Key,
    /// Sent to the server first when it changed.
    pub doc: Option<&'a Doc>,
    pub method: &'a str,
    pub params: &'a Value,
}

/// Never a partial list: a server that is not ready says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Value {
        value: Value,
        /// How long after its start the server first answered ready.
        ready_after: Duration,
    },
    NotReady {
        state: Readiness,
        /// Since the start.
        elapsed: Duration,
    },
    /// No server can answer now (given up, waiting to restart, too many servers busy, or the machine is busy).
    Unavailable(String),
    /// The server answered with an error, or did not answer in time.
    Failed(String),
}

/// For the log and the metrics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub key: Key,
    pub kind: EventKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// Stopped after `idle-timeout` without a query.
    Idle,
    Evicted,
    /// Memory passed `max-rss`; the next call starts it again.
    OverMemory,
    Crashed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub key: Key,
    /// `starting`, `indexing`, `ready`, `failed`, `restarting` or `gave-up`.
    pub state: &'static str,
    /// Resident bytes, when readable.
    pub rss: Option<u64>,
    /// Since its last query.
    pub idle_for: Duration,
}

struct Running {
    server: Box<dyn Server>,
    started_at: Duration,
    last_used: Duration,
    ready_after: Option<Duration>,
    docs: HashMap<String, (i64, u64)>,
}

struct Down {
    retry_at: Duration,
    gave_up: bool,
}

pub struct Host<Sp: Spawner> {
    spawner: Sp,
    section: LspSection,
    running: HashMap<Key, Running>,
    down: HashMap<Key, Down>,
    supervisors: HashMap<Key, Supervisor>,
}

impl<Sp: Spawner> std::fmt::Debug for Host<Sp> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Host")
            .field("running", &self.running.len())
            .field("down", &self.down.len())
            .finish_non_exhaustive()
    }
}

/// The server entry's own cap wins over the section's.
fn rss_cap(section: &LspSection, lang: &str) -> u64 {
    let size = section
        .server(lang)
        .and_then(|entry| entry.max_rss)
        .unwrap_or(section.max_rss);

    u64::from(size.bytes())
}

fn text_hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn to_std(value: ob_units::Duration) -> Duration {
    Duration::from_millis(u64::from(value.millis()))
}

const STOP_DEADLINE: Duration = Duration::from_secs(5);

impl<Sp: Spawner> Host<Sp> {
    #[must_use]
    pub fn new(spawner: Sp, section: LspSection) -> Self {
        Self {
            spawner,
            section,
            running: HashMap::new(),
            down: HashMap::new(),
            supervisors: HashMap::new(),
        }
    }

    pub fn query(&mut self, request: &Request<'_>, now: Duration) -> Answer {
        let Request {
            key,
            doc,
            method,
            params,
        } = *request;
        let query_timeout = to_std(self.section.query_timeout);

        self.serve(key, doc, now, |server| {
            server.call(method, params, query_timeout)
        })
    }

    /// The errors and warnings the server holds for `doc`, after showing it the file's current text.
    ///
    /// The value is `{"items": [...], "ageMs": n}`, `ageMs` being how long ago the server published the list, so a
    /// caller can tell a fresh answer from the last one. Waits at most `wait` for a list published after this call; a
    /// server that never published one for the file is [`Answer::Failed`].
    pub fn diagnostics(&mut self, key: &Key, doc: &Doc, wait: Duration, now: Duration) -> Answer {
        let since = Instant::now();

        self.serve(key, Some(doc), now, |server| {
            match server.published(&doc.uri, since, wait)? {
                Some(report) => Ok(json!({
                    "items": report.items,
                    "ageMs": u64::try_from(report.age.as_millis()).unwrap_or(u64::MAX),
                })),
                None => Err(ClientError::Server(
                    "the server has not published diagnostics for the file".into(),
                )),
            }
        })
    }

    fn serve(
        &mut self,
        key: &Key,
        doc: Option<&Doc>,
        now: Duration,
        act: impl FnOnce(&mut dyn Server) -> Result<Value, ClientError>,
    ) -> Answer {
        if let Some(refusal) = self.refuse_while_down(key, now) {
            return refusal;
        }
        if !self.running.contains_key(key)
            && let Err(refusal) = self.start(key, now)
        {
            return *refusal;
        }
        let start_wait = to_std(self.section.start_wait);
        let Some(slot) = self.running.get_mut(key) else {
            return Answer::Unavailable("the server is gone".into());
        };
        if !slot.server.running() {
            return self.crashed(key, now);
        }
        slot.last_used = now;
        match slot.server.ready_within(start_wait) {
            Ok(_) => {
                slot.ready_after
                    .get_or_insert_with(|| now.saturating_sub(slot.started_at));
            }
            Err(ClientError::Timeout(_)) => {
                return Answer::NotReady {
                    state: slot.server.state(),
                    elapsed: now.saturating_sub(slot.started_at),
                };
            }
            Err(ClientError::Server(message)) => {
                self.stop_server(key);
                self.note_crash(key, now);
                return Answer::Unavailable(message);
            }
            Err(_) => return self.crashed(key, now),
        }
        if let Some(found) = doc
            && let Err(error) = sync_doc(slot, found)
        {
            return Answer::Failed(error.to_string());
        }
        let ready_after = slot.ready_after.unwrap_or_default();

        match act(slot.server.as_mut()) {
            Ok(value) => Answer::Value { value, ready_after },
            Err(ClientError::Exited | ClientError::Write(_)) => self.crashed(key, now),
            Err(error) => Answer::Failed(error.to_string()),
        }
    }

    /// Call it on a timer.
    pub fn sweep(&mut self, now: Duration) -> Vec<Event> {
        let timeout = to_std(self.section.idle_timeout);
        let mut events = Vec::new();
        let keys: Vec<Key> = self.running.keys().cloned().collect();

        for key in keys {
            let Some(slot) = self.running.get_mut(&key) else {
                continue;
            };
            let kind = if !slot.server.running() {
                self.running.remove(&key);
                self.note_crash(&key, now);
                EventKind::Crashed
            } else if is_idle(slot.last_used, now, timeout) {
                self.stop_server(&key);
                EventKind::Idle
            } else if self
                .spawner
                .rss(slot.server.process_id())
                .is_some_and(|bytes| bytes > rss_cap(&self.section, &key.lang))
            {
                self.stop_server(&key);
                EventKind::OverMemory
            } else {
                continue;
            };
            events.push(Event { key, kind });
        }

        events
    }

    /// Also forgets their crash history.
    pub fn stop_where(&mut self, matches: impl Fn(&Key) -> bool) -> Vec<Key> {
        let keys: Vec<Key> = self
            .running
            .keys()
            .chain(self.down.keys())
            .filter(|key| matches(key))
            .cloned()
            .collect();
        for key in &keys {
            self.stop_server(key);
            self.down.remove(key);
            self.supervisors.remove(key);
        }

        keys
    }

    /// Includes those waiting to restart.
    #[must_use]
    pub fn status(&self, now: Duration) -> Vec<Status> {
        let mut rows: Vec<Status> = self
            .running
            .iter()
            .map(|(key, slot)| Status {
                key: key.clone(),
                state: match slot.server.state() {
                    Readiness::Starting => "starting",
                    Readiness::Indexing => "indexing",
                    Readiness::Ready => "ready",
                    Readiness::Failed => "failed",
                },
                rss: self.spawner.rss(slot.server.process_id()),
                idle_for: now.saturating_sub(slot.last_used),
            })
            .chain(self.down.iter().map(|(key, down)| Status {
                key: key.clone(),
                state: if down.gave_up {
                    "gave-up"
                } else {
                    "restarting"
                },
                rss: None,
                idle_for: Duration::ZERO,
            }))
            .collect();
        rows.sort_by(|left, right| left.key.cmp(&right.key));

        rows
    }

    #[must_use]
    pub fn keys(&self) -> Vec<Key> {
        self.running.keys().cloned().collect()
    }

    /// For changes behind the server's back (a branch switch, a shell edit): open documents among them are closed so it
    /// reads them again. `false` when no server runs for `key`.
    pub fn changed(&mut self, key: &Key, uris: &[String]) -> bool {
        let Some(slot) = self.running.get_mut(key) else {
            return false;
        };
        for uri in uris {
            if slot.docs.remove(uri).is_some() {
                drop(slot.server.tell(
                    "textDocument/didClose",
                    &json!({"textDocument": {"uri": uri}}),
                ));
            }
        }
        let changes: Vec<Value> = uris
            .iter()
            .map(|uri| json!({"uri": uri, "type": 2}))
            .collect();

        slot.server
            .tell(
                "workspace/didChangeWatchedFiles",
                &json!({"changes": changes}),
            )
            .is_ok()
    }

    /// A running server keeps the daemon from exiting for being idle.
    #[must_use]
    pub fn busy(&self) -> bool {
        !self.running.is_empty()
    }

    fn refuse_while_down(&mut self, key: &Key, now: Duration) -> Option<Answer> {
        let down = self.down.get(key)?;
        if down.gave_up {
            return Some(Answer::Unavailable(
                "the server crashed too often and is not restarted".into(),
            ));
        }
        if now < down.retry_at {
            let wait = down.retry_at.saturating_sub(now);
            return Some(Answer::Unavailable(format!(
                "the server crashed and restarts in {}s",
                wait.as_secs().saturating_add(1)
            )));
        }
        self.down.remove(key);

        None
    }

    fn start(&mut self, key: &Key, now: Duration) -> Result<(), Box<Answer>> {
        if self.section.server(&key.lang).is_none() {
            return Err(Box::new(Answer::Unavailable(format!(
                "no server is configured for {}",
                key.lang
            ))));
        }
        if self.section.polite && !self.spawner.may_start() {
            return Err(Box::new(Answer::Unavailable(
                "the machine is busy; a cold start waits".into(),
            )));
        }
        let candidates: Vec<Candidate> = self
            .running
            .iter()
            .map(|(other, slot)| Candidate {
                key: other.clone(),
                last_used: slot.last_used,
                busy: false,
            })
            .collect();
        let max = usize::try_from(self.section.max_servers).unwrap_or(usize::MAX);
        match admit(&candidates, max, self.section.on_full) {
            Admission::Admit => {}
            Admission::Evict(victim) => self.stop_server(&victim),
            Admission::Full => {
                return Err(Box::new(Answer::Unavailable(format!(
                    "the machine-wide limit of {max} language servers is reached (lsp.max-servers); \
                     refused, nothing was started. Use text search, or retry once a server idles out"
                ))));
            }
        }
        match self.spawner.spawn(key, &self.section) {
            Ok(server) => {
                self.running.insert(
                    key.clone(),
                    Running {
                        server,
                        started_at: now,
                        last_used: now,
                        ready_after: None,
                        docs: HashMap::new(),
                    },
                );
                Ok(())
            }
            Err(error) => {
                self.note_crash(key, now);
                Err(Box::new(Answer::Unavailable(error.to_string())))
            }
        }
    }

    fn crashed(&mut self, key: &Key, now: Duration) -> Answer {
        self.running.remove(key);
        self.note_crash(key, now);

        Answer::Unavailable("the server exited".into())
    }

    fn note_crash(&mut self, key: &Key, now: Duration) {
        let policy = self.section.restart;
        let supervisor = self
            .supervisors
            .entry(key.clone())
            .or_insert_with(|| Supervisor::new(policy));
        let down = match supervisor.record_crash(now) {
            Retry::After(wait) => Down {
                retry_at: now.saturating_add(wait),
                gave_up: false,
            },
            Retry::GiveUp => Down {
                retry_at: now,
                gave_up: true,
            },
        };
        self.down.insert(key.clone(), down);
    }

    fn stop_server(&mut self, key: &Key) {
        if let Some(slot) = self.running.remove(key) {
            slot.server.stop(STOP_DEADLINE);
        }
    }
}

/// Resends only when the text changed.
fn sync_doc(slot: &mut Running, doc: &Doc) -> Result<(), ClientError> {
    let hash = text_hash(&doc.text);
    match slot.docs.get(&doc.uri).copied() {
        Some((_, known)) if known == hash => Ok(()),
        Some((version, _)) => {
            let next = version.saturating_add(1);
            slot.server.tell(
                "textDocument/didChange",
                &json!({"textDocument": {"uri": doc.uri, "version": next},
                    "contentChanges": [{"text": doc.text}]}),
            )?;
            slot.docs.insert(doc.uri.clone(), (next, hash));
            Ok(())
        }
        None => {
            slot.server.tell(
                "textDocument/didOpen",
                &json!({"textDocument": {"uri": doc.uri, "languageId": doc.language_id,
                    "version": 1, "text": doc.text}}),
            )?;
            slot.docs.insert(doc.uri.clone(), (1, hash));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests;
