//! The pool of servers one daemon owns: start on demand, bound, reap and answer, over a process port.
//!
//! [`Host`] knows nothing about processes or clocks. A [`Spawner`] starts servers and says whether the machine can take
//! one now; a [`Server`] is one running conversation. The real ones wrap [`crate::Client`]; the tests use fakes. One lock
//! guards the whole pool, so a call that has to start a server holds the others for at most `start-wait`.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::client::{Client, ClientError, Report};
use crate::config::LspSection;
use crate::policy::{Admission, Candidate, Key, Retry, Supervisor, admit, is_idle};
use crate::ready::Readiness;

/// The conversation with one server.
pub trait Talk: Send {
    /// Wait until the server reports itself ready.
    ///
    /// # Errors
    /// [`ClientError::Timeout`] past `deadline`; another error when the server fails or exits.
    fn ready_within(&mut self, deadline: Duration) -> Result<Duration, ClientError>;
    /// Send a request and wait for its answer.
    ///
    /// # Errors
    /// Any [`ClientError`] from the exchange.
    fn call(
        &mut self,
        method: &str,
        params: &Value,
        deadline: Duration,
    ) -> Result<Value, ClientError>;
    /// Send a notification.
    ///
    /// # Errors
    /// [`ClientError::Write`] when the server is gone.
    fn tell(&mut self, method: &str, params: &Value) -> Result<(), ClientError>;
    /// The diagnostics for `uri` published at or after `since`, waiting at most `wait`; the last list when none came in time.
    /// A talker that cannot hear diagnostics has none.
    ///
    /// # Errors
    /// [`ClientError::Exited`] when the server is gone.
    fn diagnostics(
        &mut self,
        _uri: &str,
        _since: Instant,
        _wait: Duration,
    ) -> Result<Option<Report>, ClientError> {
        Ok(None)
    }
}

/// One running server, as the host uses it.
pub trait Server: Talk {
    /// Where the server is in its start.
    fn state(&self) -> Readiness;
    /// Whether the process still runs.
    fn running(&mut self) -> bool;
    /// The process id, for resource readings.
    fn process_id(&self) -> u32;
    /// Ask the server to exit and reap it.
    fn stop(self: Box<Self>, deadline: Duration);
}

/// Starts servers.
pub trait Spawner: Send {
    /// Whether the machine can take a cold start now (the daemon's pressure rules).
    fn may_start(&self) -> bool;
    /// Start and handshake one server for `key`.
    ///
    /// # Errors
    /// [`ClientError::Spawn`] when the program cannot start, or any error of the handshake.
    fn spawn(&self, key: &Key, section: &LspSection) -> Result<Box<dyn Server>, ClientError>;
    /// Resident memory in bytes of a server process and its children, when it can be read.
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
    fn diagnostics(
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

/// A file the server must know before a query about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    /// The `file://` URI.
    pub uri: String,
    /// The language id the protocol wants (`rust`, `typescript`).
    pub language_id: String,
    /// The file's current text.
    pub text: String,
}

/// One query: which server, the file it is about, and the call.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// The server to ask.
    pub key: &'a Key,
    /// The file the call is about, sent to the server first when it changed.
    pub doc: Option<&'a Doc>,
    /// The protocol method.
    pub method: &'a str,
    /// Its parameters.
    pub params: &'a Value,
}

/// The answer to one query. Never a partial list: a server that is not ready says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The server's result, from a ready server.
    Value {
        /// The JSON result.
        value: Value,
        /// How long after its start the server first answered ready.
        ready_after: Duration,
    },
    /// The server runs and is still loading: ask again later.
    NotReady {
        /// The server's own state.
        state: Readiness,
        /// How long it has been starting.
        elapsed: Duration,
    },
    /// No server can answer now (given up, waiting to restart, too many servers busy, or the machine is busy).
    Unavailable(String),
    /// The server answered with an error, or did not answer in time.
    Failed(String),
}

/// Something the pool did on its own, for the log and the metrics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// The server concerned.
    pub key: Key,
    /// What happened.
    pub kind: EventKind,
}

/// The kind of an [`Event`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// Stopped after `idle-timeout` without a query.
    Idle,
    /// Stopped to make room for another server.
    Evicted,
    /// Stopped because its memory passed `max-rss`; the next call starts it again.
    OverMemory,
    /// The process exited by itself.
    Crashed,
}

/// One row of `/lsp/status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// The server.
    pub key: Key,
    /// `starting`, `indexing`, `ready`, `failed`, `restarting` or `gave-up`.
    pub state: &'static str,
    /// Resident bytes, when readable.
    pub rss: Option<u64>,
    /// How long since its last query.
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

/// The servers of one daemon.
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

/// The resident-memory cap of a language's server: its own entry's, else the section's.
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
    /// An empty pool under `section`'s bounds.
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

    /// Answer one query for `key` at time `now`, starting the server when there is none.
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

    /// The errors and warnings the server holds for `doc`, after showing it the file's current text. The value is
    /// `{"items": [...], "ageMs": n}`: `ageMs` is how long ago the server published the list, so a caller can tell a fresh answer
    /// from the last one. Waits at most `wait` for a list published after this call; a server that never published one for the file
    /// is [`Answer::Failed`].
    pub fn diagnostics(
        &mut self,
        key: &Key,
        doc: &Doc,
        wait: Duration,
        now: Duration,
    ) -> Answer {
        let since = Instant::now();

        self.serve(key, Some(doc), now, |server| {
            match server.diagnostics(&doc.uri, since, wait)? {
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

    /// Start the server if needed, wait until it is ready, show it `doc`, then run `act` on it.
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

    /// Stop what has gone quiet, grown too large or died. Call it on a timer.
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

    /// Stop every server whose key `matches`, and forget their crash history.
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

    /// Every server the pool knows, running or waiting to restart.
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

    /// The servers that run now.
    #[must_use]
    pub fn keys(&self) -> Vec<Key> {
        self.running.keys().cloned().collect()
    }

    /// Tell a running server that files changed on disk behind its back (a branch switch, a shell edit). Documents it holds
    /// open among them are closed so it reads them again. False when no server runs for `key`.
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

    /// Whether any server runs, which keeps the daemon from exiting for being idle.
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

/// Tell the server about a file once, and again only when its text changed.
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
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::config::OnFull;

    #[derive(Default)]
    struct World {
        log: Mutex<Vec<String>>,
        ready: AtomicBool,
        alive: AtomicBool,
        may_start: AtomicBool,
        spawned: AtomicUsize,
        rss: AtomicUsize,
    }

    impl World {
        fn record(&self, line: &str) {
            if let Ok(mut log) = self.log.lock() {
                log.push(line.to_owned());
            }
        }
    }

    struct Fake(Arc<World>);

    impl Talk for Fake {
        fn ready_within(&mut self, deadline: Duration) -> Result<Duration, ClientError> {
            if self.0.ready.load(Ordering::SeqCst) {
                Ok(Duration::ZERO)
            } else {
                Err(ClientError::Timeout(deadline))
            }
        }
        fn call(&mut self, method: &str, _: &Value, _: Duration) -> Result<Value, ClientError> {
            self.0.record(method);
            Ok(json!(["hit"]))
        }
        fn tell(&mut self, method: &str, _: &Value) -> Result<(), ClientError> {
            self.0.record(method);
            Ok(())
        }
        fn diagnostics(
            &mut self,
            _: &str,
            _: Instant,
            wait: Duration,
        ) -> Result<Option<Report>, ClientError> {
            self.0.record("diagnostics");
            Ok((wait > Duration::ZERO).then(|| Report {
                items: vec![json!({"severity": 1})],
                age: Duration::from_millis(40),
            }))
        }
    }

    impl Server for Fake {
        fn state(&self) -> Readiness {
            if self.0.ready.load(Ordering::SeqCst) {
                Readiness::Ready
            } else {
                Readiness::Indexing
            }
        }
        fn running(&mut self) -> bool {
            self.0.alive.load(Ordering::SeqCst)
        }
        fn process_id(&self) -> u32 {
            7
        }
        fn stop(self: Box<Self>, _: Duration) {
            self.0.record("stop");
        }
    }

    struct Ports(Arc<World>);

    impl Spawner for Ports {
        fn may_start(&self) -> bool {
            self.0.may_start.load(Ordering::SeqCst)
        }
        fn spawn(&self, _: &Key, _: &LspSection) -> Result<Box<dyn Server>, ClientError> {
            self.0.spawned.fetch_add(1, Ordering::SeqCst);
            self.0.alive.store(true, Ordering::SeqCst);
            Ok(Box::new(Fake(Arc::clone(&self.0))))
        }
        fn rss(&self, _: u32) -> Option<u64> {
            u64::try_from(self.0.rss.load(Ordering::SeqCst)).ok()
        }
    }

    fn host(max_servers: u32) -> (Host<Ports>, Arc<World>) {
        host_with(max_servers, OnFull::Refuse)
    }

    fn host_with(max_servers: u32, on_full: OnFull) -> (Host<Ports>, Arc<World>) {
        let world = Arc::new(World::default());
        world.may_start.store(true, Ordering::SeqCst);
        world.ready.store(true, Ordering::SeqCst);
        let section = LspSection {
            enabled: true,
            max_servers,
            on_full,
            ..LspSection::default()
        };

        (Host::new(Ports(Arc::clone(&world)), section), world)
    }

    fn key(root: &str) -> Key {
        Key {
            root: PathBuf::from(root),
            lang: "rust".into(),
        }
    }

    fn secs(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    fn ask(host: &mut Host<Ports>, root: &str, now: u64) -> Answer {
        let request = Request {
            key: &key(root),
            doc: None,
            method: "workspace/symbol",
            params: &json!({}),
        };
        host.query(&request, secs(now))
    }

    fn log(world: &World) -> Vec<String> {
        world.log.lock().unwrap().clone()
    }

    #[test]
    fn a_server_that_is_still_indexing_answers_not_ready_never_a_list() {
        let (mut pool, world) = host(3);
        world.ready.store(false, Ordering::SeqCst);

        let answer = ask(&mut pool, "/a", 4);

        assert_eq!(
            answer,
            Answer::NotReady {
                state: Readiness::Indexing,
                elapsed: Duration::ZERO
            }
        );
        assert_eq!(log(&world), Vec::<String>::new());
    }

    #[test]
    fn a_document_is_opened_once_and_changed_only_when_its_text_changes() {
        let (mut pool, world) = host(3);
        let doc = |text: &str| Doc {
            uri: "file:///a/lib.rs".into(),
            language_id: "rust".into(),
            text: text.into(),
        };
        for text in ["one", "one", "two"] {
            let found = doc(text);
            let request = Request {
                key: &key("/a"),
                doc: Some(&found),
                method: "q",
                params: &json!({}),
            };
            pool.query(&request, secs(1));
        }

        assert_eq!(
            log(&world),
            [
                "textDocument/didOpen",
                "q",
                "q",
                "textDocument/didChange",
                "q"
            ]
        );
    }

    #[test]
    fn a_new_server_evicts_the_least_recently_used_one_at_the_cap() {
        let (mut pool, world) = host_with(2, OnFull::EvictIdle);
        ask(&mut pool, "/a", 1);
        ask(&mut pool, "/b", 2);
        ask(&mut pool, "/a", 3);
        ask(&mut pool, "/c", 4);

        let roots: Vec<PathBuf> = pool
            .status(secs(4))
            .into_iter()
            .map(|row| row.key.root)
            .collect();

        assert_eq!(roots, [PathBuf::from("/a"), PathBuf::from("/c")]);
        assert_eq!(world.spawned.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn the_cap_refuses_a_new_server_and_touches_no_running_one() {
        let (mut pool, world) = host(2);
        ask(&mut pool, "/a", 1);
        ask(&mut pool, "/b", 2);

        let refused = ask(&mut pool, "/c", 3);

        let Answer::Unavailable(words) = refused else {
            panic!("{refused:?}")
        };
        assert!(words.contains("limit of 2 language servers"), "{words}");
        assert_eq!(world.spawned.load(Ordering::SeqCst), 2);
        assert!(!log(&world).contains(&"stop".to_owned()));
        assert_eq!(pool.keys().len(), 2);
    }

    #[test]
    fn a_language_cap_replaces_the_section_cap() {
        let (mut pool, world) = host(3);
        pool.section.servers[0].max_rss =
            Some(ob_units::ByteSize::from(ob_units::Bytes::from(1024)));
        ask(&mut pool, "/a", 0);
        world.rss.store(2048, Ordering::SeqCst);

        let events = pool.sweep(secs(1));

        assert_eq!(
            events.first().map(|event| event.kind),
            Some(EventKind::OverMemory)
        );
    }

    #[test]
    fn sweep_stops_an_idle_server_and_the_next_call_starts_it_again() {
        let (mut pool, world) = host(3);
        ask(&mut pool, "/a", 0);

        let events = pool.sweep(secs(181));
        ask(&mut pool, "/a", 182);

        assert_eq!(
            events,
            [Event {
                key: key("/a"),
                kind: EventKind::Idle
            }]
        );
        assert_eq!(world.spawned.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_server_over_the_memory_cap_is_stopped() {
        let (mut pool, world) = host(3);
        ask(&mut pool, "/a", 0);
        world.rss.store(5 * 1024 * 1024 * 1024, Ordering::SeqCst);

        let events = pool.sweep(secs(1));

        assert_eq!(
            events.first().map(|event| event.kind),
            Some(EventKind::OverMemory)
        );
    }

    fn crash(pool: &mut Host<Ports>, world: &World, now: u64) {
        world.alive.store(false, Ordering::SeqCst);
        ask(pool, "/a", now);
    }

    #[test]
    fn a_crash_backs_off_then_restarts() {
        let (mut pool, world) = host(3);
        ask(&mut pool, "/a", 0);

        crash(&mut pool, &world, 1);
        assert!(matches!(ask(&mut pool, "/a", 2), Answer::Unavailable(_)));
        assert_eq!(world.spawned.load(Ordering::SeqCst), 1);

        assert!(matches!(ask(&mut pool, "/a", 4), Answer::Value { .. }));
        assert_eq!(world.spawned.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn five_crashes_in_the_window_give_up() {
        let (mut pool, world) = host(3);
        ask(&mut pool, "/a", 0);
        for second in [10, 80, 150, 220] {
            crash(&mut pool, &world, second);
            ask(&mut pool, "/a", second + 60);
        }
        crash(&mut pool, &world, 300);

        assert_eq!(
            pool.status(secs(300)).first().map(|row| row.state),
            Some("gave-up")
        );
    }

    #[test]
    fn a_busy_machine_refuses_a_cold_start_but_not_a_warm_query() {
        let (mut pool, world) = host(3);
        world.may_start.store(false, Ordering::SeqCst);
        assert!(matches!(ask(&mut pool, "/a", 0), Answer::Unavailable(_)));

        world.may_start.store(true, Ordering::SeqCst);
        ask(&mut pool, "/a", 1);
        world.may_start.store(false, Ordering::SeqCst);

        assert!(matches!(ask(&mut pool, "/a", 2), Answer::Value { .. }));
    }

    #[test]
    fn changed_files_close_their_open_documents_and_notify_the_server() {
        let (mut pool, world) = host(3);
        let found = Doc {
            uri: "file:///a/lib.rs".into(),
            language_id: "rust".into(),
            text: "one".into(),
        };
        let request = Request {
            key: &key("/a"),
            doc: Some(&found),
            method: "q",
            params: &json!({}),
        };
        pool.query(&request, secs(1));

        assert!(pool.changed(&key("/a"), &["file:///a/lib.rs".to_owned()]));
        assert!(!pool.changed(&key("/nope"), &[]));
        pool.query(&request, secs(2));

        assert_eq!(
            log(&world),
            [
                "textDocument/didOpen",
                "q",
                "textDocument/didClose",
                "workspace/didChangeWatchedFiles",
                "textDocument/didOpen",
                "q"
            ]
        );
    }

    #[test]
    fn diagnostics_show_the_file_first_and_carry_their_age() {
        let (mut pool, world) = host(3);
        let found = Doc {
            uri: "file:///a/lib.rs".into(),
            language_id: "rust".into(),
            text: "one".into(),
        };

        let heard = pool.diagnostics(&key("/a"), &found, Duration::from_millis(300), secs(1));
        let silent = pool.diagnostics(&key("/a"), &found, Duration::ZERO, secs(2));

        assert_eq!(
            heard,
            Answer::Value {
                value: json!({"items": [{"severity": 1}], "ageMs": 40}),
                ready_after: Duration::ZERO
            }
        );
        assert!(matches!(silent, Answer::Failed(_)));
        assert_eq!(
            log(&world),
            ["textDocument/didOpen", "diagnostics", "diagnostics"]
        );
    }

    #[test]
    fn stop_where_stops_matching_servers_and_forgets_their_crashes() {
        let (mut pool, world) = host(3);
        ask(&mut pool, "/a/x", 0);
        ask(&mut pool, "/b", 0);

        let stopped = pool.stop_where(|item| item.root.starts_with("/a"));

        assert_eq!(stopped, [key("/a/x")]);
        assert_eq!(log(&world).iter().filter(|line| *line == "stop").count(), 1);
        assert!(pool.busy());
    }
}
