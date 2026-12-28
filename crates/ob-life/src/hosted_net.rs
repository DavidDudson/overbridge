//! [`crate::hosted`]'s transport: std-only HTTP/1.1 over obd's unix socket, one connection per call
//! (`connection: close`).
//!
//! A call reads its whole answer under `CALL_TIMEOUT`; an attach streams the de-chunked body with no read
//! limit, since a session may stay quiet as long as the agent thinks.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write as _};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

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

    /// Send a request and read the answer's head; the body is left to read.
    fn open(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        limit: Option<Duration>,
    ) -> Option<(u16, Body<BufReader<UnixStream>>)> {
        let mut stream = UnixStream::connect(&self.sock).ok()?;
        stream.set_read_timeout(limit).ok()?;
        stream.set_write_timeout(limit).ok()?;
        let payload = body.unwrap_or_default();
        let mut head =
            format!("{method} {path} HTTP/1.1\r\nhost: overbridge\r\nconnection: close\r\n");
        for (name, value) in &self.headers {
            write!(head, "{name}: {value}\r\n").ok()?;
        }
        write!(head, "content-length: {}\r\n\r\n", payload.len()).ok()?;
        stream.write_all(head.as_bytes()).ok()?;
        stream.write_all(payload).ok()?;
        let mut reader = BufReader::new(stream);
        let (status, framing) = read_head(&mut reader)?;

        Some((status, Body::new(reader, framing)))
    }
}

impl SessionApi for SocketApi {
    fn call(&self, method: &str, path: &str, body: Option<&[u8]>) -> Option<Reply> {
        let limit = match path {
            "/gh/read" => GH_READ_TIMEOUT,
            _ if path.starts_with("/agent/ensure/") => ENSURE_TIMEOUT,
            _ => CALL_TIMEOUT,
        };
        let (status, mut answer) = self.open(method, path, body, Some(limit))?;
        let mut bytes = Vec::new();
        answer.read_to_end(&mut bytes).ok()?;

        Some(Reply {
            status,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }

    fn attach(&self, ws: &str) -> Option<Box<dyn Read>> {
        let (status, answer) = self.open("GET", &format!("/session/{ws}/attach"), None, None)?;

        (status == 200).then(|| -> Box<dyn Read> { Box::new(answer) })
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

/// How the body of an answer is delimited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Framing {
    Chunked,
    Length(usize),
    UntilClose,
}

/// The status and body framing of an answer; the reader is left at the first byte of the body.
fn read_head(reader: &mut impl BufRead) -> Option<(u16, Framing)> {
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let status = line.split(' ').nth(1)?.trim().parse().ok()?;
    let mut framing = Framing::UntilClose;
    loop {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let text = line.trim_end();
        if text.is_empty() {
            return Some((status, framing));
        }
        let (name, value) = text.split_once(':')?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("transfer-encoding") && value.eq_ignore_ascii_case("chunked") {
            framing = Framing::Chunked;
        } else if name.eq_ignore_ascii_case("content-length") && framing != Framing::Chunked {
            framing = value.parse().map_or(Framing::UntilClose, Framing::Length);
        }
    }
}

/// The body of an answer: chunk framing removed, ended where the framing says.
struct Body<Source: BufRead> {
    source: Source,
    framing: Framing,
    /// Bytes of the current chunk (or of the length) still to read.
    left: usize,
    done: bool,
}

impl<Source: BufRead> Body<Source> {
    fn new(source: Source, framing: Framing) -> Self {
        Self {
            source,
            framing,
            left: if let Framing::Length(len) = framing {
                len
            } else {
                0
            },
            done: framing == Framing::Length(0),
        }
    }

    /// The size line of the next chunk; false at the last chunk.
    fn next_chunk(&mut self) -> std::io::Result<bool> {
        let mut line = String::new();
        self.source.read_line(&mut line)?;
        let size = line.trim().split(';').next().unwrap_or_default();
        self.left = usize::from_str_radix(size, 16)
            .map_err(|source| std::io::Error::new(std::io::ErrorKind::InvalidData, source))?;

        Ok(self.left > 0)
    }

    /// The current chunk (or the whole length) is read: skip the CRLF that ends a chunk, or finish.
    fn end_unit(&mut self) -> std::io::Result<()> {
        match self.framing {
            Framing::Chunked => {
                let mut crlf = [0_u8; 2];
                self.source.read_exact(&mut crlf)
            }
            Framing::Length(_) | Framing::UntilClose => {
                self.done = true;

                Ok(())
            }
        }
    }
}

impl<Source: BufRead> Read for Body<Source> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.framing == Framing::Chunked && self.left == 0 && !self.next_chunk()? {
            self.done = true;

            return Ok(0);
        }
        let want = if self.framing == Framing::UntilClose {
            buf.len()
        } else {
            buf.len().min(self.left)
        };
        let Some(window) = buf.get_mut(..want) else {
            return Ok(0);
        };
        let count = self.source.read(window)?;
        if count == 0 {
            self.done = true;

            return Ok(0);
        }
        if self.framing != Framing::UntilClose {
            self.left = self.left.saturating_sub(count);
            if self.left == 0 {
                self.end_unit()?;
            }
        }

        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn read_all(raw: &[u8]) -> Option<(u16, Vec<u8>)> {
        let mut source = BufReader::new(Cursor::new(raw.to_vec()));
        let (status, framing) = read_head(&mut source)?;
        let mut out = Vec::new();
        Body::new(source, framing).read_to_end(&mut out).ok()?;

        Some((status, out))
    }

    #[rstest]
    #[case::length(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nokEXTRA", Some((200, "ok")))]
    #[case::until_close(b"HTTP/1.1 404 Not Found\r\n\r\nnope", Some((404, "nope")))]
    #[case::empty(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n", Some((200, "")))]
    #[case::chunked(
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;ext=1\r\nde\r\n0\r\n\r\n",
        Some((200, "abcde"))
    )]
    #[case::chunk_in_hex(
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\na\r\n0123456789\r\n0\r\n\r\n",
        Some((200, "0123456789"))
    )]
    #[case::garbage(b"garbage", None)]
    fn an_answer_is_read_by_its_framing(#[case] raw: &[u8], #[case] want: Option<(u16, &str)>) {
        let got = read_all(raw).map(|(status, body)| (status, String::from_utf8(body).unwrap()));

        assert_eq!(got, want.map(|(status, body)| (status, body.to_owned())));
    }

    #[test]
    fn a_bad_chunk_size_is_an_error() {
        assert_eq!(
            read_all(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\nzz\r\n"),
            None
        );
    }
}
