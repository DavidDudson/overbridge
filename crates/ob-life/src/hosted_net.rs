//! [`crate::hosted`]'s transport: [`ob_daemon_http`] over obd's socket, one connection per call.
//!
//! A call reads its whole answer under `CALL_TIMEOUT`; an attach streams the body with no read limit, since a session
//! may stay quiet as long as the agent thinks.

use std::io::{BufReader, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ob_daemon_http::{Limits, Request, connect, exchange, receive, send};

use crate::hosted::{Reply, SessionApi};

/// How long one call may take to be sent and answered.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// An ensure builds the launch, which obd limits to 30 s.
const ENSURE_TIMEOUT: Duration = Duration::from_secs(35);
/// `/gh/read` waits on GitHub. Giving up sooner would run `gh` beside a read the server is still making: the
/// largest request the route takes is ten queries of at most 30 s each.
const GH_READ_TIMEOUT: Duration = Duration::from_secs(330);

/// The session host at a socket, calling with the identity headers of the caller (`obd_client::Client::headers`).
#[derive(Clone)]
pub struct SocketApi {
    sock: PathBuf,
    headers: Vec<(String, String)>,
    holders: Option<PathBuf>,
    revive: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for SocketApi {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("SocketApi")
            .field("sock", &self.sock)
            .field("holders", &self.holders)
            .finish_non_exhaustive()
    }
}

impl SocketApi {
    #[must_use]
    pub const fn new(sock: PathBuf, headers: Vec<(String, String)>) -> Self {
        Self {
            sock,
            headers,
            holders: None,
            revive: None,
        }
    }

    /// Starts the server again with `revive` when a pane waits for it.
    #[must_use]
    pub fn reviving(mut self, revive: Arc<dyn Fn() + Send + Sync>) -> Self {
        self.revive = Some(revive);
        self
    }

    /// Knows the sessions whose holders keep their files in `dir`.
    #[must_use]
    pub fn holding(mut self, dir: PathBuf) -> Self {
        self.holders = Some(dir);
        self
    }

    fn fields(&self) -> Vec<(&str, &str)> {
        self.headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect()
    }
}

impl SessionApi for SocketApi {
    fn call(&self, method: &str, path: &str, body: Option<&[u8]>) -> Option<Reply> {
        let limit = match path {
            "/gh/read" => GH_READ_TIMEOUT,
            _ if path.starts_with("/agent/ensure/") => ENSURE_TIMEOUT,
            _ => CALL_TIMEOUT,
        };
        let request = Request {
            method,
            path,
            headers: &self.fields(),
            body: Some(body.unwrap_or_default()),
        };
        let limits = Limits {
            idle: limit,
            total: None,
            max: None,
        };
        let answer = exchange(&self.sock, &request, limits).ok()?;

        Some(Reply {
            status: answer.head.status,
            body: String::from_utf8_lossy(&answer.body).into_owned(),
        })
    }

    fn attach(&self, ws: &str) -> Option<Box<dyn Read>> {
        let path = format!("/session/{ws}/attach");
        let request = Request {
            method: "GET",
            path: &path,
            headers: &self.fields(),
            body: Some(&[]),
        };
        let mut stream = connect(&self.sock, CALL_TIMEOUT).ok()?;
        send(&mut stream, &request).ok()?;
        let (head, body) = receive(BufReader::new(stream)).ok()?;

        (head.status == 200).then(|| -> Box<dyn Read> { Box::new(body) })
    }

    fn held(&self, id: &str) -> bool {
        self.holders
            .as_deref()
            .is_some_and(|dir| ob_pty::holder::held(dir, id))
    }

    fn revive(&self) {
        if let Some(revive) = &self.revive {
            revive();
        }
    }
}
