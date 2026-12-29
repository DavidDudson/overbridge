//! A live CDP session over the browser's debugging pipe.
//!
//! A reader thread sends [`Decoder`] messages over a channel, so the caller (the GUI's tick) never blocks. Frames are decoded by the caller, on its own thread.

use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::ChildStdin;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};

use serde_json::Value;

use crate::cdp::{DecodeError, Decoder, Message, encode_in};
use crate::child::ChildProcess;
use crate::driver::{Process as _, ProcessError};

const READ_BYTES: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Start(#[from] ProcessError),
    #[error("browser pipe closed: {0}")]
    Write(#[from] std::io::Error),
    #[error("the browser exited")]
    Closed,
}

#[derive(Debug)]
enum Link {
    /// A browser of our own, which ends with the session.
    Owned {
        process: ChildProcess,
        pid: u32,
        input: ChildStdin,
    },
    /// Somebody else's, reached through its holder.
    Held(UnixStream),
}

/// Dropping it ends the browser's process group when the session started it, and only disconnects from a held one.
#[derive(Debug)]
pub struct CdpSession {
    link: Link,
    next_id: u64,
    events: Receiver<Result<Message, DecodeError>>,
    reader: Option<JoinHandle<()>>,
}

impl CdpSession {
    /// # Errors
    ///
    /// The program could not be spawned.
    pub fn start(
        program: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    ) -> Result<Self, SessionError> {
        let mut process = ChildProcess::new(program, args, env);
        let (pid, input, output) = process.launch_piped()?;
        let (sender, events) = mpsc::channel();
        let reader = thread::spawn(move || read_messages(output, &sender));

        Ok(Self {
            link: Link::Owned {
                process,
                pid,
                input,
            },
            next_id: 1,
            events,
            reader: Some(reader),
        })
    }

    /// A client of the holder listening on `socket` (see [`crate::serve`]).
    ///
    /// # Errors
    ///
    /// Nothing listens there.
    pub fn connect(socket: &Path) -> Result<Self, SessionError> {
        let stream = crate::hold::connect(socket)?;
        let output = stream.try_clone()?;
        let (sender, events) = mpsc::channel();
        let reader = thread::spawn(move || read_messages(output, &sender));

        Ok(Self {
            link: Link::Held(stream),
            next_id: 1,
            events,
            reader: Some(reader),
        })
    }

    /// The browser this session started; a held one is its holder's to name.
    #[must_use]
    pub const fn pid(&self) -> Option<u32> {
        match &self.link {
            Link::Owned { pid, .. } => Some(*pid),
            Link::Held(_) => None,
        }
    }

    /// Returns the id the response will carry.
    ///
    /// # Errors
    ///
    /// The browser closed its end of the pipe.
    pub fn send(&mut self, method: &str, params: &Value) -> Result<u64, SessionError> {
        self.send_in(None, method, params)
    }

    /// Inside the page session `session`; returns the response's id.
    ///
    /// # Errors
    ///
    /// The browser closed its end of the pipe.
    pub fn send_in(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: &Value,
    ) -> Result<u64, SessionError> {
        let id = self.next_id;

        let input: &mut dyn Write = match &mut self.link {
            Link::Owned { input, .. } => input,
            Link::Held(stream) => stream,
        };

        input.write_all(&encode_in(id, method, params, session))?;
        input.flush()?;
        self.next_id = self.next_id.saturating_add(1);

        Ok(id)
    }

    #[must_use]
    /// Never waits.
    pub fn drain(&self) -> Vec<Result<Message, DecodeError>> {
        self.events.try_iter().collect()
    }

    /// `None` when nothing came within `limit_ms`.
    ///
    /// # Errors
    ///
    /// The browser has exited and everything it sent has been read.
    pub fn next(
        &self,
        limit_ms: u64,
    ) -> Result<Option<Result<Message, DecodeError>>, SessionError> {
        match self
            .events
            .recv_timeout(std::time::Duration::from_millis(limit_ms))
        {
            Ok(message) => Ok(Some(message)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(SessionError::Closed),
        }
    }
}

type Sender = mpsc::Sender<Result<Message, DecodeError>>;

/// Stops early when nobody listens.
fn read_messages(mut output: impl Read, sender: &Sender) {
    let mut decoder = Decoder::new();
    let mut buffer = vec![0_u8; READ_BYTES];

    while let Ok(read) = output.read(&mut buffer) {
        let Some(bytes) = buffer.get(..read).filter(|bytes| !bytes.is_empty()) else {
            return;
        };

        if !forward(decoder.push(bytes), sender) {
            return;
        }
    }
}

fn forward(messages: Vec<Result<Message, DecodeError>>, sender: &Sender) -> bool {
    messages
        .into_iter()
        .all(|message| sender.send(message).is_ok())
}

impl Drop for CdpSession {
    fn drop(&mut self) {
        match &mut self.link {
            Link::Owned { process, pid, .. } => process.terminate(*pid),
            Link::Held(stream) => stream.shutdown(Shutdown::Both).unwrap_or_default(),
        }

        if let Some(reader) = self.reader.take() {
            // the reader ends at end of file; a panic in it has nothing left to tell us
            reader.join().unwrap_or_default();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Answers request 1 on fd 4 after the first byte on fd 3, then waits to be ended.
    fn echo() -> CdpSession {
        CdpSession::start(
            "sh".to_owned(),
            vec![
                "-c".to_owned(),
                "head -c1 <&3 >/dev/null; printf '{\"id\":1}\\0' >&4; sleep 30".to_owned(),
                "stub".to_owned(),
                "--remote-debugging-pipe".to_owned(),
            ],
            Vec::new(),
        )
        .unwrap()
    }

    #[test]
    fn a_request_written_to_the_pipe_comes_back_as_its_response() {
        let mut session = echo();
        let id = session.send("Page.enable", &json!({})).unwrap();

        assert_eq!(id, 1);
        assert_eq!(
            session.next(5_000).unwrap(),
            Some(Ok(Message::Response {
                id: 1,
                outcome: Ok(Value::Null)
            }))
        );
    }

    #[test]
    fn a_browser_that_exits_is_reported_once_its_messages_are_read() {
        let session = CdpSession::start(
            "sh".to_owned(),
            vec![
                "-c".to_owned(),
                "exit 0".to_owned(),
                "stub".to_owned(),
                "--remote-debugging-pipe".to_owned(),
            ],
            Vec::new(),
        )
        .unwrap();

        assert!(matches!(session.next(5_000), Err(SessionError::Closed)));
    }

    #[test]
    fn dropping_the_session_ends_the_browser() {
        let session = echo();
        let pid = session.pid().unwrap();

        drop(session);

        assert!(
            !Path::new(&format!("/proc/{pid}")).exists(),
            "the browser outlived its session"
        );
    }
}
