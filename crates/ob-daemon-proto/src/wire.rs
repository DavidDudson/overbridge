//! Names and shapes a client and the daemon share over the socket.

use std::time::Duration;

use serde_json::Value;

/// The handshake route.
pub const HELLO: &str = "/v1/hello";
pub const VERSION_HEADER: &str = "x-overbridge-version";
/// The caller's build time (seconds since epoch), sent only when it has one.
pub const BUILD_HEADER: &str = "x-overbridge-build";
/// The route a history read is posted to.
pub const HISTORY_ROUTE: &str = "/history";
/// A client starts the server at most this often; obd does the same for the one it fronts.
pub const START_LOCK: Duration = Duration::from_secs(30);

/// A reply answered whole: its status and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: String,
}

impl Reply {
    #[must_use]
    pub fn json(status: u16, body: &Value) -> Self {
        Self {
            status,
            body: body.to_string(),
        }
    }
}
