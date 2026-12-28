//! Client of the PTY host's wire: one request per unix-socket connection, so a GUI that dies takes nothing with it.
//!
//! A request and its reply are one JSON line each; after the `attach` reply come [`FrameDecoder`] frames. Calls
//! block, with a time limit on everything but the attach stream.

use std::collections::BTreeMap;
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use thiserror::Error;

use crate::frame::{Frame, FrameDecoder, FrameError};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// The replay of a long scrollback arrives as one frame.
const DEFAULT_MAX_FRAME: usize = 64 * 1024 * 1024;
/// A JSON number array costs up to four characters a byte, and the daemon refuses a request line over 1 MiB.
const INPUT_CHUNK: usize = 16 * 1024;
const READ_CHUNK: usize = 64 * 1024;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("ptyd connection: {0}")]
    Io(#[from] io::Error),
    #[error("ptyd refused: {0}")]
    Daemon(String),
    #[error("ptyd sent an unexpected reply: {0}")]
    Protocol(String),
    #[error("attach stream: {0}")]
    Frame(#[from] FrameError),
    /// No exit frame: the daemon went away.
    #[error("attach stream closed")]
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientConfig {
    pub timeout: Duration,
    /// Bounds the scrollback a replay may carry.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnRequest {
    pub argv: Vec<String>,
    /// Added to the daemon's.
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
    pub columns: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitInfo {
    /// When the process exited by itself.
    pub code: Option<i32>,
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

/// Holds no connection: each call opens its own.
#[derive(Debug, Clone)]
pub struct PtydClient {
    socket: PathBuf,
    config: ClientConfig,
    starter: Option<Starter>,
    client: String,
}

#[derive(Clone)]
struct Starter(Arc<dyn Fn() + Send + Sync>);

impl std::fmt::Debug for Starter {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("Starter")
    }
}

impl PtydClient {
    #[must_use]
    pub fn new(socket: impl Into<PathBuf>, config: ClientConfig) -> Self {
        Self {
            socket: socket.into(),
            config,
            starter: None,
            client: String::new(),
        }
    }

    /// Input and size then count only while it holds control (see [`PtydClient::attach_control`]).
    #[must_use]
    pub fn with_client(mut self, client: impl Into<String>) -> Self {
        self.client = client.into();

        self
    }

    /// Runs `start` when nothing listens, then connects once more. `start` owns the waiting: it returns when the host
    /// answers or it gave up.
    #[must_use]
    pub fn with_starter(mut self, start: impl Fn() + Send + Sync + 'static) -> Self {
        self.starter = Some(Starter(Arc::new(start)));

        self
    }

    #[must_use]
    pub fn socket(&self) -> &Path {
        &self.socket
    }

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

    /// Returns the process id.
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

    /// Split into requests the daemon accepts.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or refuses.
    pub fn input(&self, id: &str, bytes: &[u8]) -> Result<(), SessionError> {
        for chunk in bytes.chunks(INPUT_CHUNK) {
            self.call(&self.named(json!({ "op": "input", "id": id, "bytes": chunk })))?;
        }
        Ok(())
    }

    /// The program redraws when the size differs from before.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or refuses.
    pub fn resize(&self, id: &str, columns: u16, rows: u16) -> Result<(), SessionError> {
        self.call(&self.named(json!({ "op": "resize", "id": id, "rows": rows, "cols": columns })))
            .map(drop)
    }

    /// The replay of what the screen held, then live output.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or refuses (no such session).
    pub fn attach(&self, id: &str) -> Result<Attachment, SessionError> {
        self.open(&self.named(json!({ "op": "attach", "id": id })))
    }

    /// The controller is the only client whose input and size reach the program. Control lasts as long as the
    /// stream; `take` takes it from its holder, else a held session is refused.
    ///
    /// # Errors
    /// [`SessionError::Daemon`] when another client holds control and `take` is false; otherwise as [`PtydClient::attach`].
    pub fn attach_control(&self, id: &str, take: bool) -> Result<Attachment, SessionError> {
        self.open(&self.named(json!({ "op": "attach", "id": id, "mode": "control", "take": take })))
    }

    /// A client without a name sends none.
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
        limit_reads(reader.get_ref(), None)?;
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

/// macOS answers `EINVAL` once the peer has closed. A read then cannot block, and what the peer sent is still there.
fn limit_reads(stream: &UnixStream, limit: Option<Duration>) -> io::Result<()> {
    match stream.set_read_timeout(limit) {
        Err(err) if err.kind() == io::ErrorKind::InvalidInput => Ok(()),
        other => other,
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

#[derive(Debug)]
pub struct Attachment {
    reader: BufReader<UnixStream>,
    decoder: FrameDecoder,
    chunk: Vec<u8>,
}

impl Attachment {
    /// Empty when `wait` runs out. A zero `wait` is raised to 1 ms: a socket read cannot have a zero limit.
    ///
    /// # Errors
    /// [`SessionError::Closed`] when the daemon ended the stream, [`SessionError::Frame`] for a refused frame,
    /// [`SessionError::Io`] for a broken socket.
    pub fn read(&mut self, wait: Duration) -> Result<Vec<Frame>, SessionError> {
        limit_reads(
            self.reader.get_ref(),
            Some(wait.max(Duration::from_millis(1))),
        )?;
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
