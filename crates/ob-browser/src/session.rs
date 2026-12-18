//! A live CDP session over the browser's debugging pipe: requests out, decoded messages in.
//!
//! A reader thread owns the browser's output, reassembles messages with [`Decoder`] and hands them over a channel, so
//! the caller (the GUI's tick) never blocks on the pipe. Frames are the caller's to decode, on a thread of its own.

use std::io::{Read as _, Write as _};
use std::process::{ChildStdin, ChildStdout};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};

use serde_json::Value;

use crate::cdp::{DecodeError, Decoder, Message, encode_in};
use crate::child::ChildProcess;
use crate::driver::{Process as _, ProcessError};

const READ_BYTES: usize = 64 * 1024;

/// The pipe could not be used.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Start(#[from] ProcessError),
    #[error("browser pipe closed: {0}")]
    Write(#[from] std::io::Error),
    #[error("the browser exited")]
    Closed,
}

/// A running browser and the CDP conversation with it. Dropping it ends the browser's process group.
#[derive(Debug)]
pub struct CdpSession {
    process: ChildProcess,
    pid: u32,
    input: ChildStdin,
    next_id: u64,
    events: Receiver<Result<Message, DecodeError>>,
    reader: Option<JoinHandle<()>>,
}

impl CdpSession {
    /// Starts `program` with its debugging pipe open.
    ///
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
            process,
            pid,
            input,
            next_id: 1,
            events,
            reader: Some(reader),
        })
    }

    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.pid
    }

    /// Sends one request; the id its response will carry.
    ///
    /// # Errors
    ///
    /// The browser closed its end of the pipe.
    pub fn send(&mut self, method: &str, params: &Value) -> Result<u64, SessionError> {
        self.send_in(None, method, params)
    }

    /// Sends one request inside the page session `session`; the id its response will carry.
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

        self.input
            .write_all(&encode_in(id, method, params, session))?;
        self.input.flush()?;
        self.next_id = self.next_id.saturating_add(1);

        Ok(id)
    }

    #[must_use]
    /// What the browser has sent since the last call, without waiting.
    pub fn drain(&self) -> Vec<Result<Message, DecodeError>> {
        self.events.try_iter().collect()
    }

    /// Waits up to `limit_ms` for the next message; `None` when none came in time.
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

/// Reads the browser's output until it closes, passing each message on; stops early when nobody listens.
fn read_messages(mut output: ChildStdout, sender: &Sender) {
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
        self.process.terminate(self.pid);

        if let Some(reader) = self.reader.take() {
            // the reader ends on the pipe's end of file; a panic in it has nothing left to tell us
            reader.join().unwrap_or_default();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A stand-in browser: after the first byte on fd 3 it answers request 1 on fd 4 and waits to be ended.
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
        let pid = session.pid();

        drop(session);

        assert!(
            !std::path::Path::new(&format!("/proc/{pid}")).exists(),
            "the browser outlived its session"
        );
    }
}
