//! The registry of hosted sessions by name; it outlives every client.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::backend::{ExitInfo, PtyBackend, Signal};
use crate::error::PtyError;
use crate::session::Session;
use crate::spec::{Size, SpawnSpec};

/// One row of `Host::list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: String,
    pub pid: Option<u32>,
    pub exit: Option<ExitInfo>,
}

pub struct Host {
    backend: Box<dyn PtyBackend>,
    scrollback_cap: usize,
    sessions: Mutex<BTreeMap<String, Arc<Session>>>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host")
            .field("scrollback_cap", &self.scrollback_cap)
            .finish_non_exhaustive()
    }
}

impl Host {
    #[must_use]
    pub fn new(backend: Box<dyn PtyBackend>, scrollback_cap: usize) -> Self {
        Self {
            backend,
            scrollback_cap,
            sessions: Mutex::new(BTreeMap::new()),
        }
    }

    fn map(&self) -> MutexGuard<'_, BTreeMap<String, Arc<Session>>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Start `id`. A running session of that name refuses; an ended one is replaced.
    ///
    /// # Errors
    ///
    /// [`PtyError::Exists`] when a session of that name is running; otherwise the errors of [`Session::start`].
    pub fn spawn(&self, id: &str, spec: &SpawnSpec, size: Size) -> Result<Arc<Session>, PtyError> {
        let mut map = self.map();
        if map.get(id).is_some_and(|live| live.running()) {
            return Err(PtyError::Exists(id.to_owned()));
        }
        let session = Session::start(self.backend.as_ref(), spec, size, self.scrollback_cap)?;
        map.insert(id.to_owned(), Arc::clone(&session));
        drop(map);

        Ok(session)
    }

    /// The session named `id`.
    ///
    /// # Errors
    ///
    /// [`PtyError::Unknown`] when there is no such session.
    pub fn get(&self, id: &str) -> Result<Arc<Session>, PtyError> {
        self.map()
            .get(id)
            .cloned()
            .ok_or_else(|| PtyError::Unknown(id.to_owned()))
    }

    /// Forget an ended session.
    ///
    /// # Errors
    ///
    /// [`PtyError::Unknown`] when there is no such session; [`PtyError::Exists`] when it is still running.
    pub fn reap(&self, id: &str) -> Result<(), PtyError> {
        let mut map = self.map();
        match map.get(id) {
            None => Err(PtyError::Unknown(id.to_owned())),
            Some(session) if session.running() => Err(PtyError::Exists(id.to_owned())),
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

    /// Whether any session still runs: the daemon must not idle-exit while one does.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.map().values().any(|session| session.running())
    }

    /// Ask every running session to stop.
    pub fn stop_all(&self, signal: Signal) {
        for session in self.map().values() {
            drop(session.signal(signal));
        }
    }
}
