//! The calls of obd's agent session host (`/session/*`, `crates/obd/src/session_route.rs`).
//!
//! [`crate::hosted_net::SocketApi`] is the real transport; tests fake [`SessionApi`].

/// One answer of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: String,
}

/// The calls of the host. `None` is any failure to reach it.
pub trait SessionApi {
    /// One request with its whole answer.
    fn call(&self, method: &str, path: &str, body: Option<&[u8]>) -> Option<Reply>;
    /// Start the host again if it does not run.
    fn revive(&self) {}
}

/// Whether the host is asked at all: always, unless the server is disabled with `OVERBRIDGE_NO_SERVER`.
#[must_use]
pub fn enabled(var: &dyn Fn(&str) -> Option<String>) -> bool {
    var("OVERBRIDGE_NO_SERVER").is_none_or(|value| value.is_empty())
}
