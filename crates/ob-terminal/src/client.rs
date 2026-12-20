//! The client side of `ptyd`'s wire: one request per unix-socket connection, so a GUI that dies takes nothing with it.
//!
//! A request is one line of JSON and the reply is one line. After the reply to `attach` the connection carries the
//! frames [`FrameDecoder`] splits. The calls block, with a time limit on everything but the attach stream.

use std::collections::BTreeMap;
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use thiserror::Error;

use crate::frame::{Frame, FrameDecoder, FrameError};

/// Request time limit unless the caller says otherwise.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// Largest attach frame accepted unless the caller says otherwise; the replay of a long scrollback arrives as one.
const DEFAULT_MAX_FRAME: usize = 64 * 1024 * 1024;
/// Bytes of input in one request: a JSON array of numbers costs up to four characters a byte, and the daemon refuses a
/// request line over 1 MiB.
const INPUT_CHUNK: usize = 16 * 1024;
/// Bytes read from the attach stream at a time.
const READ_CHUNK: usize = 64 * 1024;

/// What goes wrong talking to `ptyd`.
#[derive(Debug, Error)]
pub enum SessionError {
    /// The socket could not be reached or broke.
    #[error("ptyd connection: {0}")]
    Io(#[from] io::Error),
    /// The daemon answered with an error.
    #[error("ptyd refused: {0}")]
    Daemon(String),
    /// The daemon answered with something that is not the protocol.
    #[error("ptyd sent an unexpected reply: {0}")]
    Protocol(String),
    /// The attach stream carried a frame the decoder refuses.
    #[error("attach stream: {0}")]
    Frame(#[from] FrameError),
    /// The attach stream ended without an exit frame: the daemon went away.
    #[error("attach stream closed")]
    Closed,
}

/// Tunables of a [`PtydClient`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientConfig {
    /// How long a request may take to be answered.
    pub timeout: Duration,
    /// The largest attach frame accepted, which bounds the scrollback a replay may carry.
    pub max_frame_bytes: usize,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            max_frame_bytes: DEFAULT_MAX_FRAME,
        }
    }
}

/// What to run, and the size to run it at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnRequest {
    /// The command and its arguments.
    pub argv: Vec<String>,
    /// Environment added to the daemon's.
    pub env: BTreeMap<String, String>,
    /// Working directory.
    pub cwd: PathBuf,
    /// Width in cells.
    pub columns: u16,
    /// Height in rows.
    pub rows: u16,
}

/// How a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitInfo {
    /// The exit code, when the process exited by itself.
    pub code: Option<i32>,
    /// The signal that ended it, when one did.
    pub signal: Option<String>,
}

impl ExitInfo {
    pub(crate) fn parse(payload: &[u8]) -> Result<Self, SessionError> {
        let value: Value = serde_json::from_slice(payload)
            .map_err(|err| SessionError::Protocol(format!("exit frame: {err}")))?;
        Ok(Self {
            code: value
                .get("code")
                .and_then(Value::as_i64)
                .and_then(|code| i32::try_from(code).ok()),
            signal: value
                .get("signal")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }
}

/// A handle on a `ptyd` socket. It holds no connection: each call opens its own.
#[derive(Debug, Clone)]
pub struct PtydClient {
    socket: PathBuf,
    config: ClientConfig,
    starter: Option<Starter>,
    client: String,
}

/// What starts the host when nothing listens on its socket.
#[derive(Clone)]
struct Starter(Arc<dyn Fn() + Send + Sync>);

impl std::fmt::Debug for Starter {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("Starter")
    }
}

impl PtydClient {
    /// A client for the daemon listening on `socket`.
    #[must_use]
    pub fn new(socket: impl Into<PathBuf>, config: ClientConfig) -> Self {
        Self {
            socket: socket.into(),
            config,
            starter: None,
            client: String::new(),
        }
    }

    /// Name this client to the host, so its input and size count only while it holds control (see [`PtydClient::attach_control`]).
    #[must_use]
    pub fn with_client(mut self, client: impl Into<String>) -> Self {
        self.client = client.into();

        self
    }

    /// Start the host with `start` when nothing listens on the socket, then connect once more. `start` owns the waiting: it returns
    /// when the host answers or it gave up.
    #[must_use]
    pub fn with_starter(mut self, start: impl Fn() + Send + Sync + 'static) -> Self {
        self.starter = Some(Starter(Arc::new(start)));

        self
    }

    /// The socket this client talks to.
    #[must_use]
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Whether the daemon hosts a running session called `id`.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or answers badly.
    pub fn running(&self, id: &str) -> Result<bool, SessionError> {
        let reply = self.call(&json!({ "op": "list" }))?;
        let sessions = reply
            .get("sessions")
            .and_then(Value::as_array)
            .ok_or_else(|| SessionError::Protocol(format!("list without sessions: {reply}")))?;
        Ok(sessions.iter().any(|item| {
            item.get("id").and_then(Value::as_str) == Some(id)
                && item.get("running").and_then(Value::as_bool) == Some(true)
        }))
    }

    /// Starts a session and returns its process id.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached, or refuses (an id already running, a command that will not
    /// start).
    pub fn spawn(&self, id: &str, request: &SpawnRequest) -> Result<Option<u32>, SessionError> {
        let reply = self.call(&json!({
            "op": "spawn",
            "id": id,
            "argv": request.argv,
            "env": request.env,
            "cwd": request.cwd,
            "rows": request.rows,
            "cols": request.columns,
        }))?;
        Ok(reply
            .get("pid")
            .and_then(Value::as_u64)
            .and_then(|pid| u32::try_from(pid).ok()))
    }

    /// Writes bytes to the session's terminal, in requests the daemon accepts.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or refuses.
    pub fn input(&self, id: &str, bytes: &[u8]) -> Result<(), SessionError> {
        for chunk in bytes.chunks(INPUT_CHUNK) {
            self.call(&self.named(json!({ "op": "input", "id": id, "bytes": chunk })))?;
        }
        Ok(())
    }

    /// Tells the session its terminal changed size; the program redraws when the size differs from before.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or refuses.
    pub fn resize(&self, id: &str, columns: u16, rows: u16) -> Result<(), SessionError> {
        self.call(&self.named(json!({ "op": "resize", "id": id, "rows": rows, "cols": columns })))
            .map(drop)
    }

    /// Opens the attach stream: the replay of what the screen held, then live output.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or refuses (no such session).
    pub fn attach(&self, id: &str) -> Result<Attachment, SessionError> {
        self.open(&self.named(json!({ "op": "attach", "id": id })))
    }

    /// Opens the attach stream as the controller: the only client whose input and size reach the program. Control lasts as long
    /// as the stream; `take` takes it from the client holding it, else a held session is refused.
    ///
    /// # Errors
    /// [`SessionError::Daemon`] when another client holds control and `take` is false; otherwise as [`PtydClient::attach`].
    pub fn attach_control(&self, id: &str, take: bool) -> Result<Attachment, SessionError> {
        self.open(&self.named(json!({ "op": "attach", "id": id, "mode": "control", "take": take })))
    }

    /// The request with this client's name on it; a client without one sends none, as before.
    fn named(&self, mut request: Value) -> Value {
        if !self.client.is_empty()
            && let Some(fields) = request.as_object_mut()
        {
            fields.insert("client".to_owned(), Value::String(self.client.clone()));
        }

        request
    }

    fn open(&self, request: &Value) -> Result<Attachment, SessionError> {
        let stream = self.connect()?;
        let mut reader = BufReader::new(stream);
        send(reader.get_mut(), request)?;
        let reply = read_reply(&mut reader)?;
        checked(reply)?;
        reader.get_ref().set_read_timeout(None)?;
        Ok(Attachment {
            reader,
            decoder: FrameDecoder::new(self.config.max_frame_bytes),
            chunk: vec![0_u8; READ_CHUNK],
        })
    }

    fn reach(&self) -> io::Result<UnixStream> {
        let first = UnixStream::connect(&self.socket);
        let (Err(err), Some(starter)) = (&first, &self.starter) else {
            return first;
        };
        if !matches!(
            err.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
        ) {
            return first;
        }
        (starter.0)();

        UnixStream::connect(&self.socket)
    }

    fn connect(&self) -> Result<UnixStream, SessionError> {
        let stream = self.reach()?;
        stream.set_read_timeout(Some(self.config.timeout))?;
        stream.set_write_timeout(Some(self.config.timeout))?;
        Ok(stream)
    }

    fn call(&self, request: &Value) -> Result<Value, SessionError> {
        let mut reader = BufReader::new(self.connect()?);
        send(reader.get_mut(), request)?;
        checked(read_reply(&mut reader)?)
    }
}

fn send(stream: &mut UnixStream, request: &Value) -> Result<(), SessionError> {
    let mut line = request.to_string();
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    Ok(())
}

fn read_reply(reader: &mut BufReader<UnixStream>) -> Result<Value, SessionError> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Err(SessionError::Closed);
    }
    serde_json::from_str(&line).map_err(|err| SessionError::Protocol(format!("{err}: {line}")))
}

fn checked(reply: Value) -> Result<Value, SessionError> {
    let refusal = reply
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_owned);
    refusal.map_or(Ok(reply), |message| Err(SessionError::Daemon(message)))
}

/// An open attach stream.
#[derive(Debug)]
pub struct Attachment {
    reader: BufReader<UnixStream>,
    decoder: FrameDecoder,
    chunk: Vec<u8>,
}

impl Attachment {
    /// Waits up to `wait` for output and returns the frames it completes, none when the time ran out. A zero `wait`
    /// is raised to one millisecond, since a socket read cannot have no limit and none at once.
    ///
    /// # Errors
    /// [`SessionError::Closed`] when the daemon ended the stream, [`SessionError::Frame`] for a refused frame,
    /// [`SessionError::Io`] for a broken socket.
    pub fn read(&mut self, wait: Duration) -> Result<Vec<Frame>, SessionError> {
        self.reader
            .get_ref()
            .set_read_timeout(Some(wait.max(Duration::from_millis(1))))?;
        match self.reader.read(&mut self.chunk) {
            Ok(0) => Err(SessionError::Closed),
            Ok(count) => Ok(self
                .decoder
                .push(self.chunk.get(..count).unwrap_or_default())?),
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Ok(Vec::new())
            }
            Err(err) => Err(err.into()),
        }
    }
}
