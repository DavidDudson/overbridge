//! One language server child over stdio: spawn, handshake, requests, notifications and the diagnostics it publishes.
//!
//! Blocking on purpose. obd runs a server's conversation on its own thread; a request waits on a channel with a deadline, so
//! nothing here sleeps or polls. Messages the server sends that nobody asked for (status, diagnostics, requests for
//! configuration) are handled while a request waits, so the one pipeline stays single-flight.

use std::collections::HashMap;
use std::io::{Read, Write as _};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use thiserror::Error;

use crate::frame::{Decoder, encode};
use crate::ready::{Readiness, Tracker};

/// How many bytes the reader asks the pipe for at once.
const READ_CHUNK: usize = 64 * 1024;

/// What can go wrong talking to a server.
#[derive(Debug, Error)]
pub enum ClientError {
    /// The server program could not be started.
    #[error("cannot start {program}: {source}")]
    Spawn {
        /// The program that failed to start.
        program: String,
        /// The operating system's reason.
        source: std::io::Error,
    },
    /// Writing to the server failed, usually because it has exited.
    #[error("cannot write to the server: {0}")]
    Write(#[from] std::io::Error),
    /// The server did not answer inside the deadline.
    #[error("no answer from the server within {0:?}")]
    Timeout(Duration),
    /// The server closed its output.
    #[error("the server has exited")]
    Exited,
    /// The server answered with an error object.
    #[error("the server returned an error: {0}")]
    Server(String),
}

/// A published diagnostics list and when it arrived.
#[derive(Debug, Clone)]
struct Published {
    items: Vec<Value>,
    at: Instant,
}

/// The diagnostics a server last published for one file, and how long ago.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The LSP diagnostic objects.
    pub items: Vec<Value>,
    /// Time since the server published them.
    pub age: Duration,
}

/// A running server and the conversation with it.
#[derive(Debug)]
pub struct Client {
    child: Child,
    stdin: ChildStdin,
    incoming: Receiver<Value>,
    next_id: u64,
    tracker: Tracker,
    diagnostics: HashMap<String, Published>,
}

impl Client {
    /// Start `program` with `args`, working in `root`. The handshake is a separate step ([`Client::initialize`]).
    ///
    /// # Errors
    /// [`ClientError::Spawn`] when the program cannot start.
    pub fn spawn(program: &str, args: &[&str], root: &Path) -> Result<Self, ClientError> {
        let mut child = Command::new(program)
            .args(args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|source| ClientError::Spawn {
                program: program.to_owned(),
                source,
            })?;
        let stdin = child.stdin.take().ok_or(ClientError::Exited)?;
        let stdout = child.stdout.take().ok_or(ClientError::Exited)?;
        let (sender, incoming) = mpsc::channel();

        thread::spawn(move || read_messages(stdout, &sender));

        Ok(Self {
            child,
            stdin,
            incoming,
            next_id: 1,
            tracker: Tracker::new(),
            diagnostics: HashMap::new(),
        })
    }

    /// The server's process id, for resource readings.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Kill the process and reap it, with no goodbye. For a server that never finished its handshake.
    pub fn kill(mut self) {
        drop(self.child.kill());
        drop(self.child.wait());
    }

    /// Whether the process still runs.
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Where the server is in its start.
    #[must_use]
    pub const fn readiness(&self) -> Readiness {
        self.tracker.state()
    }

    /// Count a server that sends no status notification as ready once its handshake is done. Call it after `initialize`.
    pub const fn assume_ready(&mut self) {
        self.tracker.assume_ready();
    }

    /// The handshake: `initialize`, then `initialized`. `options` is the server's own initialization options.
    ///
    /// # Errors
    /// Any [`ClientError`] from the exchange.
    pub fn initialize(
        &mut self,
        root: &Path,
        options: &Value,
        deadline: Duration,
    ) -> Result<Value, ClientError> {
        let params = json!({
            "processId": std::process::id(),
            "rootUri": file_uri(root),
            "capabilities": {
                "textDocument": {"publishDiagnostics": {}, "synchronization": {}},
                "window": {"workDoneProgress": true},
                "experimental": {"serverStatusNotification": true}
            },
            "initializationOptions": options,
            "workspaceFolders": [{"uri": file_uri(root), "name": "root"}]
        });
        let answer = self.request("initialize", &params, deadline)?;
        self.notify("initialized", &json!({}))?;
        self.tracker.handshake_done();

        Ok(answer)
    }

    /// Send a notification.
    ///
    /// # Errors
    /// [`ClientError::Write`] when the server is gone.
    pub fn notify(&mut self, method: &str, params: &Value) -> Result<(), ClientError> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// Send a request and wait for its answer, handling whatever else the server says meanwhile.
    ///
    /// # Errors
    /// [`ClientError::Timeout`] past `deadline`, [`ClientError::Server`] for an error answer, [`ClientError::Exited`] when the
    /// server closes its output.
    pub fn request(
        &mut self,
        method: &str,
        params: &Value,
        deadline: Duration,
    ) -> Result<Value, ClientError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let until = deadline_from(Instant::now(), deadline);

        loop {
            let message = self.receive(until, deadline)?;

            if message.get("id") == Some(&json!(id)) && message.get("method").is_none() {
                return answer_of(&message);
            }
        }
    }

    /// Wait until the server reports itself ready. Returns how long it took.
    ///
    /// # Errors
    /// [`ClientError::Timeout`] if it is not ready by `deadline`; [`ClientError::Server`] if it reports an error state.
    pub fn wait_ready(&mut self, deadline: Duration) -> Result<Duration, ClientError> {
        let start = Instant::now();
        let until = deadline_from(start, deadline);

        loop {
            match self.tracker.state() {
                Readiness::Ready => return Ok(start.elapsed()),
                Readiness::Failed => {
                    return Err(ClientError::Server(
                        "the server reported an error state".into(),
                    ));
                }
                Readiness::Starting | Readiness::Indexing => {
                    self.receive(until, deadline)?;
                }
            }
        }
    }

    /// Wait for any message for up to `window` and handle it. `true` when one arrived, `false` on a quiet window.
    ///
    /// # Errors
    /// [`ClientError::Exited`] when the server closes its output.
    pub fn pump(&mut self, window: Duration) -> Result<bool, ClientError> {
        match self.receive(deadline_from(Instant::now(), window), window) {
            Ok(_) => Ok(true),
            Err(ClientError::Timeout(_)) => Ok(false),
            Err(other) => Err(other),
        }
    }

    /// The diagnostics last published for `uri` and how long ago they arrived.
    #[must_use]
    pub fn diagnostics(&self, uri: &str) -> Option<(&[Value], Duration)> {
        self.diagnostics
            .get(uri)
            .map(|published| (published.items.as_slice(), published.at.elapsed()))
    }

    /// The diagnostics for `uri`, waiting up to `wait` for a list published at or after `since`. Past the wait it answers with
    /// the last list the server published, whose `age` says how stale it is, or none when it never published one.
    ///
    /// # Errors
    /// [`ClientError::Exited`] when the server closes its output while waiting.
    pub fn fresh_diagnostics(
        &mut self,
        uri: &str,
        since: Instant,
        wait: Duration,
    ) -> Result<Option<Report>, ClientError> {
        let until = deadline_from(Instant::now(), wait);

        while self
            .diagnostics
            .get(uri)
            .is_none_or(|published| published.at < since)
        {
            let remaining = until.saturating_duration_since(Instant::now());

            if remaining.is_zero() || !self.pump(remaining)? {
                break;
            }
        }

        Ok(self.diagnostics.get(uri).map(|published| Report {
            items: published.items.clone(),
            age: published.at.elapsed(),
        }))
    }

    /// Ask the server to exit and reap it. A server that ignores the request is killed.
    pub fn shutdown(mut self, deadline: Duration) {
        if self.request("shutdown", &Value::Null, deadline).is_ok() {
            drop(self.notify("exit", &Value::Null));
        }
        drop(self.child.kill());
        drop(self.child.wait());
    }

    fn send(&mut self, message: &Value) -> Result<(), ClientError> {
        self.stdin.write_all(&encode(&message.to_string()))?;
        self.stdin.flush()?;

        Ok(())
    }

    /// Take one message, fold it into the state, answer it if the server asked something, and return it.
    fn receive(&mut self, until: Instant, deadline: Duration) -> Result<Value, ClientError> {
        let remaining = until.saturating_duration_since(Instant::now());
        let message = match self.incoming.recv_timeout(remaining) {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => return Err(ClientError::Timeout(deadline)),
            Err(RecvTimeoutError::Disconnected) => return Err(ClientError::Exited),
        };

        self.tracker.observe(&message);
        self.keep_diagnostics(&message);
        self.answer_server_request(&message)?;

        Ok(message)
    }

    fn keep_diagnostics(&mut self, message: &Value) {
        if message.get("method").and_then(Value::as_str) != Some("textDocument/publishDiagnostics")
        {
            return;
        }
        let Some(params) = message.get("params") else {
            return;
        };
        let Some(uri) = params.get("uri").and_then(Value::as_str) else {
            return;
        };
        let items = params
            .get("diagnostics")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        self.diagnostics.insert(
            uri.to_owned(),
            Published {
                items,
                at: Instant::now(),
            },
        );
    }

    /// A request from the server (it has an id and a method) gets a neutral answer, or the server waits on us forever.
    fn answer_server_request(&mut self, message: &Value) -> Result<(), ClientError> {
        let (Some(id), Some(method)) = (
            message.get("id"),
            message.get("method").and_then(Value::as_str),
        ) else {
            return Ok(());
        };
        let result = if method == "workspace/configuration" {
            let count = message
                .pointer("/params/items")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            Value::Array(vec![Value::Null; count])
        } else {
            Value::Null
        };

        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }
}

/// `start` plus `span`, or `start` itself when the sum overflows (a deadline that far away is already over for our purposes).
fn deadline_from(start: Instant, span: Duration) -> Instant {
    start.checked_add(span).unwrap_or(start)
}

fn answer_of(message: &Value) -> Result<Value, ClientError> {
    message.get("error").map_or_else(
        || Ok(message.get("result").cloned().unwrap_or(Value::Null)),
        |error| Err(ClientError::Server(error.to_string())),
    )
}

/// Read the server's output until it closes, sending each decoded message. A frame error ends the stream, which the client
/// reports as the server having exited.
fn read_messages(mut stdout: impl Read, sender: &mpsc::Sender<Value>) {
    let mut decoder = Decoder::new();
    let mut chunk = vec![0_u8; READ_CHUNK];

    while let Ok(count) = stdout.read(&mut chunk) {
        let Some(bytes) = chunk.get(..count).filter(|bytes| !bytes.is_empty()) else {
            return;
        };
        let Ok(bodies) = decoder.push(bytes) else {
            return;
        };

        for body in bodies {
            let Ok(message) = serde_json::from_str::<Value>(&body) else {
                continue;
            };
            if sender.send(message).is_err() {
                return;
            }
        }
    }
}

/// A `file://` URI for an absolute path, with the characters a URI reserves escaped.
#[must_use]
pub fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for ch in path.display().to_string().chars() {
        match ch {
            ' ' => uri.push_str("%20"),
            '%' => uri.push_str("%25"),
            '#' => uri.push_str("%23"),
            '?' => uri.push_str("%3F"),
            '[' => uri.push_str("%5B"),
            ']' => uri.push_str("%5D"),
            other => uri.push(other),
        }
    }

    uri
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_file_uri_escapes_what_a_uri_reserves() {
        assert_eq!(file_uri(Path::new("/a b/c")), "file:///a%20b/c");
        assert_eq!(
            file_uri(Path::new("/app/[id]/50%#a?.tsx")),
            "file:///app/%5Bid%5D/50%25%23a%3F.tsx"
        );
    }

    #[test]
    fn an_error_answer_is_an_error_and_a_missing_result_is_null() {
        let failed = json!({"id": 1, "error": {"code": 32601, "message": "no"}});
        let empty = json!({"id": 1});

        assert!(matches!(answer_of(&failed), Err(ClientError::Server(_))));
        assert_eq!(answer_of(&empty).unwrap(), Value::Null);
    }
}
