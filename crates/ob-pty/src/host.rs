//! Sessions by name; the registry outlives every client.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::backend::{Backend, ExitInfo, Signal, Spawned};
use crate::error::Failure;
use crate::session::Session;
use crate::spec::{Size, Spawn};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: String,
    pub pid: Option<u32>,
    pub exit: Option<ExitInfo>,
}

/// The one agent session every frontend of `ws` attaches to.
#[must_use]
pub fn agent_id(ws: &str) -> String {
    format!("agent-{ws}")
}

/// The session of orchestration tab `tab` (`@root`), which no `agent-<ws>` id can equal.
#[must_use]
pub fn orchestration_id(tab: &str) -> String {
    format!("orchestration-{}", tab.strip_prefix('@').unwrap_or(tab))
}

/// The propose pane obd hosts; its presence tells a waiting `propose review` the pane is open.
#[must_use]
pub fn propose_id(ws: &str) -> String {
    format!("propose-{ws}")
}

/// Under the meta directory.
pub const SOCKET_NAME: &str = "session.sock";

/// `ws` owns `agent-ws`, `propose-ws`, `gui-ws-claude`, `gui-ws-shell` and `gui-ws-editor-<16 hex>`.
///
/// A bare `ws` is nobody's, so `agent-x` is only ever workspace `x`'s. The kind is spelled out, so `gui-a-b-shell`
/// is never taken for workspace `a`.
#[must_use]
pub fn belongs_to(id: &str, ws: &str) -> bool {
    if id.strip_prefix("agent-") == Some(ws) || id.strip_prefix("propose-") == Some(ws) {
        return true;
    }
    let Some(kind) = id
        .strip_prefix("gui-")
        .and_then(|rest| rest.strip_prefix(ws))
        .and_then(|rest| rest.strip_prefix('-'))
    else {
        return false;
    };

    matches!(kind, "claude" | "shell")
        || kind.strip_prefix("editor-").is_some_and(|hash| {
            hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

pub struct Host {
    backend: Box<dyn Backend>,
    scrollback_cap: usize,
    sessions: Mutex<BTreeMap<String, Arc<Session>>>,
    /// Ids ended with their workspace: only an explicit spawn may start them again, never a supervisor.
    retired: Mutex<BTreeSet<String>>,
    /// Set while the host is being emptied; read and written under the sessions lock.
    closed: AtomicBool,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host")
            .field("scrollback_cap", &self.scrollback_cap)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy)]
enum Start {
    Explicit,
    Supervised,
}

impl Host {
    #[must_use]
    pub fn new(backend: Box<dyn Backend>, scrollback_cap: usize) -> Self {
        Self {
            backend,
            scrollback_cap,
            sessions: Mutex::new(BTreeMap::new()),
            retired: Mutex::new(BTreeSet::new()),
            closed: AtomicBool::new(false),
        }
    }

    fn map(&self) -> MutexGuard<'_, BTreeMap<String, Arc<Session>>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Refuse every start, or allow them again. A start already under way is listed once this returns.
    pub fn refuse_starts(&self, refuse: bool) {
        let _map = self.map();
        self.closed.store(refuse, Ordering::SeqCst);
    }

    /// A running session of that name refuses; an ended one is replaced.
    ///
    /// # Errors
    /// [`Failure::Exists`] when a session of that name is running; otherwise as [`Session::start`].
    pub fn spawn(&self, id: &str, spec: &Spawn, size: Size) -> Result<Arc<Session>, Failure> {
        self.start(id, spec, size, Start::Explicit)
    }

    /// [`Host::spawn`] for a supervisor: refused while the id is retired.
    ///
    /// # Errors
    /// [`Failure::Unknown`] when the id was ended with its workspace and not spawned since; otherwise as [`Host::spawn`].
    pub fn restart(&self, id: &str, spec: &Spawn, size: Size) -> Result<Arc<Session>, Failure> {
        self.start(id, spec, size, Start::Supervised)
    }

    /// Reads retirement under the sessions lock, keeping reaping's lock order (sessions, then retired).
    fn start(
        &self,
        id: &str,
        spec: &Spawn,
        size: Size,
        by: Start,
    ) -> Result<Arc<Session>, Failure> {
        let mut map = self.map();
        if self.closed.load(Ordering::SeqCst) {
            return Err(Failure::Closing);
        }
        {
            let mut retired = self
                .retired
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match by {
                Start::Supervised if retired.contains(id) => {
                    return Err(Failure::Unknown(id.to_owned()));
                }
                Start::Supervised => {}
                Start::Explicit => {
                    retired.remove(id);
                }
            }
        }
        if map.get(id).is_some_and(|live| live.running()) {
            return Err(Failure::Exists(id.to_owned()));
        }
        let session =
            Session::start_named(self.backend.as_ref(), id, spec, size, self.scrollback_cap)?;
        map.insert(id.to_owned(), Arc::clone(&session));
        drop(map);

        Ok(session)
    }

    /// Takes over a terminal that runs on its own (a holder that outlived the last host).
    ///
    /// # Errors
    /// [`Failure::Exists`] when a session of that name is running; [`Failure`] when its threads cannot start.
    pub fn adopt(&self, id: &str, spawned: Spawned) -> Result<Arc<Session>, Failure> {
        let mut map = self.map();
        if map.get(id).is_some_and(|live| live.running()) {
            return Err(Failure::Exists(id.to_owned()));
        }
        let session = Session::run(spawned, self.scrollback_cap)?;
        map.insert(id.to_owned(), Arc::clone(&session));
        drop(map);

        Ok(session)
    }

    /// # Errors
    /// [`Failure::Unknown`] when there is no such session.
    pub fn get(&self, id: &str) -> Result<Arc<Session>, Failure> {
        self.map()
            .get(id)
            .cloned()
            .ok_or_else(|| Failure::Unknown(id.to_owned()))
    }

    /// # Errors
    /// [`Failure::Unknown`] when there is no such session; [`Failure::Exists`] when it is still running.
    pub fn reap(&self, id: &str) -> Result<(), Failure> {
        let mut map = self.map();
        match map.get(id) {
            None => Err(Failure::Unknown(id.to_owned())),
            Some(session) if session.running() => Err(Failure::Exists(id.to_owned())),
            Some(_) => {
                map.remove(id);
                drop(map);
                Ok(())
            }
        }
    }

    #[must_use]
    pub fn list(&self) -> Vec<SessionInfo> {
        self.map()
            .iter()
            .map(|(id, session)| SessionInfo {
                id: id.clone(),
                pid: session.pid(),
                exit: session.exit(),
            })
            .collect()
    }

    /// Kills and forgets them, retiring the ids so a supervisor cannot revive them; one that cannot be signalled
    /// stays listed. Returns the ids dropped, then the ids kept.
    pub fn reap_workspace(&self, ws: &str) -> (Vec<String>, Vec<String>) {
        let mut map = self.map();
        let ids: Vec<String> = map
            .keys()
            .filter(|id| belongs_to(id, ws))
            .cloned()
            .collect();
        let (mut dropped, mut kept) = (Vec::new(), Vec::new());
        for id in ids {
            let ended = map.get(&id).is_none_or(|session| {
                // ended is already what is wanted
                matches!(session.signal(Signal::Kill), Ok(()) | Err(Failure::Ended))
            });
            if ended {
                map.remove(&id);
                dropped.push(id);
            } else {
                kept.push(id);
            }
        }
        self.retired
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(dropped.iter().cloned());
        drop(map);

        (dropped, kept)
    }

    /// The daemon must not idle-exit while this holds.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.map().values().any(|session| session.running())
    }

    /// The sessions keep running.
    pub fn detach_all(&self) {
        for session in self.map().values() {
            session.detach_clients();
        }
    }

    pub fn stop_all(&self, signal: Signal) {
        for session in self.map().values() {
            drop(session.signal(signal));
        }
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::{agent_id, belongs_to};

    #[test]
    fn the_agent_session_is_named_for_its_workspace() {
        assert_eq!(agent_id("w1"), "agent-w1");
        assert!(belongs_to(&agent_id("w1"), "w1"));
    }

    #[rstest]
    #[case("w1", "w1", false)]
    #[case("agent-x", "agent-x", false)]
    #[case("agent-w1", "w1", true)]
    #[case("gui-w1-claude", "w1", true)]
    #[case("gui-w1-shell", "w1", true)]
    #[case("gui-w1-editor-af63dc4c8601ec8c", "w1", true)]
    #[case("gui-w1-claude", "w", false)]
    #[case("gui-a-b-shell", "a", false)]
    #[case("gui-a-b-shell", "a-b", true)]
    #[case("gui-w1-editor-xyz", "w1", false)]
    #[case("w10", "w1", false)]
    #[case("agent-w10", "w1", false)]
    #[case("propose-w1", "w1", true)]
    #[case("propose-w10", "w1", false)]
    #[case("propose-w1", "w", false)]
    fn a_session_belongs_to_one_workspace(#[case] id: &str, #[case] ws: &str, #[case] want: bool) {
        assert_eq!(belongs_to(id, ws), want);
    }
}
