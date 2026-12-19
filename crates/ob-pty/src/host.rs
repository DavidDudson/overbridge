//! The registry of hosted sessions by name; it outlives every client.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::backend::{Backend, ExitInfo, Signal};
use crate::error::Failure;
use crate::session::Session;
use crate::spec::{Size, Spawn};

/// One row of `Host::list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: String,
    pub pid: Option<u32>,
    pub exit: Option<ExitInfo>,
}

/// Whether session `id` is one of workspace `ws`.
///
/// That is the agent's own id (`ws`, `agent-ws`) or a GUI pane `gui-ws-claude`, `gui-ws-shell`, `gui-ws-editor-<16 hex>`.
/// The kind after the workspace is spelled out, so `gui-a-b-shell` is never taken for workspace `a`.
#[must_use]
pub fn belongs_to(id: &str, ws: &str) -> bool {
    if id == ws || id.strip_prefix("agent-") == Some(ws) {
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
        || kind
            .strip_prefix("editor-")
            .is_some_and(|hash| hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

pub struct Host {
    backend: Box<dyn Backend>,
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
    pub fn new(backend: Box<dyn Backend>, scrollback_cap: usize) -> Self {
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
    /// [`Failure::Exists`] when a session of that name is running; otherwise the errors of [`Session::start`].
    pub fn spawn(&self, id: &str, spec: &Spawn, size: Size) -> Result<Arc<Session>, Failure> {
        let mut map = self.map();
        if map.get(id).is_some_and(|live| live.running()) {
            return Err(Failure::Exists(id.to_owned()));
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
    /// [`Failure::Unknown`] when there is no such session.
    pub fn get(&self, id: &str) -> Result<Arc<Session>, Failure> {
        self.map()
            .get(id)
            .cloned()
            .ok_or_else(|| Failure::Unknown(id.to_owned()))
    }

    /// Forget an ended session.
    ///
    /// # Errors
    ///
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

    /// End every session of workspace `ws` and forget it: running ones are killed first. Returns the ids dropped.
    pub fn reap_workspace(&self, ws: &str) -> Vec<String> {
        let mut map = self.map();
        let ids: Vec<String> = map.keys().filter(|id| belongs_to(id, ws)).cloned().collect();
        for id in &ids {
            if let Some(session) = map.remove(id) {
                // an ended session answers Ended: it is already what is wanted
                drop(session.signal(Signal::Kill));
            }
        }
        drop(map);

        ids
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

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::belongs_to;

    #[rstest]
    #[case("w1", "w1", true)]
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
    fn a_session_belongs_to_one_workspace(#[case] id: &str, #[case] ws: &str, #[case] want: bool) {
        assert_eq!(belongs_to(id, ws), want);
    }
}
