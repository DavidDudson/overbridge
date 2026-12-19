//! Whether a server may be asked yet.
//!
//! A language server answers early queries fast and wrong: an empty symbol list, or a reference list holding only the
//! definition. The sources behind `docs/lsp-research-notes.md` and a live check in this repo both saw it. So the daemon tracks
//! readiness from what the server says about itself and answers "not ready" until the index is built.

use serde_json::Value;

/// The server's notification that carries its health and whether it is idle (rust-analyzer's status extension).
const STATUS_METHOD: &str = "experimental/serverStatus";

/// Where a server is in its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    /// The process runs but has not finished the handshake.
    Starting,
    /// The handshake is done and the server is still loading or indexing.
    Indexing,
    /// The server reported itself idle and healthy: answers can be trusted.
    Ready,
    /// The server reported an error state (for example, it could not read the project).
    Failed,
}

/// Folds a server's notifications into a [`Readiness`].
#[derive(Debug, Clone, Copy)]
pub struct Tracker {
    state: Readiness,
}

impl Default for Tracker {
    fn default() -> Self {
        Self::new()
    }
}

impl Tracker {
    /// A server that has only just been spawned.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: Readiness::Starting,
        }
    }

    /// The current state.
    #[must_use]
    pub const fn state(&self) -> Readiness {
        self.state
    }

    /// The handshake finished: from here the server's own status decides.
    pub const fn handshake_done(&mut self) {
        if matches!(self.state, Readiness::Starting) {
            self.state = Readiness::Indexing;
        }
    }

    /// A server that sends no status notification is trusted from the end of its handshake.
    pub const fn assume_ready(&mut self) {
        if matches!(self.state, Readiness::Indexing) {
            self.state = Readiness::Ready;
        }
    }

    /// Look at one message from the server and move the state if it is a status notification.
    pub fn observe(&mut self, message: &Value) {
        if message.get("method").and_then(Value::as_str) != Some(STATUS_METHOD) {
            return;
        }
        let Some(params) = message.get("params") else {
            return;
        };
        let health = params.get("health").and_then(Value::as_str);
        let quiescent = params.get("quiescent").and_then(Value::as_bool) == Some(true);

        self.state = match (health, quiescent) {
            (Some("error"), _) => Readiness::Failed,
            (_, true) => Readiness::Ready,
            _ => Readiness::Indexing,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    fn status(health: &str, quiescent: bool) -> Value {
        json!({"method": STATUS_METHOD, "params": {"health": health, "quiescent": quiescent}})
    }

    #[rstest]
    #[case(status("ok", true), Readiness::Ready)]
    #[case(status("warning", true), Readiness::Ready)]
    #[case(status("ok", false), Readiness::Indexing)]
    #[case(status("error", true), Readiness::Failed)]
    #[case(status("error", false), Readiness::Failed)]
    fn status_notifications_decide_the_state(#[case] message: Value, #[case] expected: Readiness) {
        let mut tracker = Tracker::new();
        tracker.handshake_done();
        tracker.observe(&message);

        assert_eq!(tracker.state(), expected);
    }

    #[test]
    fn other_messages_change_nothing() {
        let mut tracker = Tracker::new();
        tracker.observe(&json!({"method": "window/logMessage", "params": {}}));
        tracker.observe(&json!({"id": 1, "result": null}));

        assert_eq!(tracker.state(), Readiness::Starting);
    }

    #[test]
    fn a_server_with_no_status_is_ready_once_the_handshake_is_done() {
        let mut tracker = Tracker::new();
        tracker.assume_ready();
        assert_eq!(tracker.state(), Readiness::Starting);

        tracker.handshake_done();
        tracker.assume_ready();

        assert_eq!(tracker.state(), Readiness::Ready);
    }

    #[test]
    fn handshake_done_does_not_undo_a_ready_state() {
        let mut tracker = Tracker::new();
        tracker.observe(&status("ok", true));
        tracker.handshake_done();

        assert_eq!(tracker.state(), Readiness::Ready);
    }
}
