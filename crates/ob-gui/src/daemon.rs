//! The shell's side of the server's unix socket: one blocking request, and the change stream.
//!
//! Requests are HTTP/1.0, so a reply is never chunked and ends when the server closes. Everything here blocks, so it runs on a
//! worker thread (`worker.rs`), never on the window's. Every call has a time limit: the socket's read and write timeouts, which
//! bound idle time, and a cap on the size of a reply.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use ob_gui_views::{Fetch, FetchError};
use serde::Deserialize;

/// The most a reply may hold before it is given up on: a view is a few kilobytes, so more is a fault.
const MAX_REPLY: u64 = 4 * 1024 * 1024;
/// The most header lines read from a reply to the change stream.
const MAX_HEADER_LINES: usize = 64;

/// A reply: its status and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) body: String,
}

/// The server's socket and how long one call may be idle.
#[derive(Debug, Clone)]
pub(crate) struct Daemon {
    sock: PathBuf,
    timeout: Duration,
}

fn unavailable(error: impl std::fmt::Display) -> FetchError {
    FetchError::Unavailable(error.to_string())
}

/// The status and body of a whole reply.
fn parse_reply(raw: &[u8]) -> Result<Reply, FetchError> {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| unavailable("the reply has no end of header"))?;
    let head = String::from_utf8_lossy(raw.get(..split).unwrap_or_default());
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| unavailable("the reply has no status"))?;
    if head.lines().any(|line| {
        line.to_ascii_lowercase()
            .starts_with("transfer-encoding: chunked")
    }) {
        return Err(unavailable("the reply is chunked"));
    }
    let body = raw.get(split.saturating_add(4)..).unwrap_or_default();

    Ok(Reply {
        status,
        body: String::from_utf8_lossy(body).into_owned(),
    })
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

/// The `error` text of a failure body, else the body.
fn failure(reply: Reply) -> FetchError {
    let message =
        serde_json::from_str::<ErrorBody>(&reply.body).map_or(reply.body, |parsed| parsed.error);

    FetchError::Status {
        status: reply.status,
        message,
    }
}

impl Daemon {
    pub(crate) const fn new(sock: PathBuf, timeout: Duration) -> Self {
        Self { sock, timeout }
    }

    fn connect(&self, idle: Option<Duration>) -> Result<UnixStream, FetchError> {
        let stream = UnixStream::connect(&self.sock).map_err(unavailable)?;
        stream.set_read_timeout(idle).map_err(unavailable)?;
        stream
            .set_write_timeout(Some(self.timeout))
            .map_err(unavailable)?;

        Ok(stream)
    }

    fn send(
        stream: &mut UnixStream,
        method: &str,
        path: &str,
        extra: &str,
        body: &str,
    ) -> Result<(), FetchError> {
        let length = if method == "POST" {
            format!("content-length: {}\r\n", body.len())
        } else {
            String::new()
        };
        let head = format!("{method} {path} HTTP/1.0\r\nhost: overbridge\r\n{extra}{length}\r\n");

        stream.write_all(head.as_bytes()).map_err(unavailable)?;
        stream.write_all(body.as_bytes()).map_err(unavailable)
    }

    /// One request, answered with whatever status the server gave.
    pub(crate) fn call(&self, method: &str, path: &str) -> Result<Reply, FetchError> {
        self.call_with(method, path, "")
    }

    /// One request with a JSON `body`, answered with whatever status the server gave.
    pub(crate) fn call_with(
        &self,
        method: &str,
        path: &str,
        body: &str,
    ) -> Result<Reply, FetchError> {
        let mut stream = self.connect(Some(self.timeout))?;
        let extra = if body.is_empty() {
            ""
        } else {
            "content-type: application/json\r\n"
        };
        Self::send(&mut stream, method, path, extra, body)?;
        let mut raw = Vec::new();
        stream
            .take(MAX_REPLY.saturating_add(1))
            .read_to_end(&mut raw)
            .map_err(unavailable)?;
        if u64::try_from(raw.len()).map_or(true, |size| size > MAX_REPLY) {
            return Err(unavailable("the reply is too large"));
        }

        parse_reply(&raw)
    }

    /// `POST path`, which the server answers with a 2xx.
    pub(crate) fn post(&self, path: &str) -> Result<(), FetchError> {
        let reply = self.call("POST", path)?;

        if (200..300).contains(&reply.status) {
            Ok(())
        } else {
            Err(failure(reply))
        }
    }

    /// Opens `GET /events` and reads its header; the reader then gives the frames as they come, with no idle limit.
    pub(crate) fn open_events(&self) -> Result<BufReader<UnixStream>, FetchError> {
        let mut stream = self.connect(None)?;
        Self::send(
            &mut stream,
            "GET",
            "/events",
            "accept: text/event-stream\r\n",
            "",
        )?;
        let mut reader = BufReader::new(stream);
        let mut status = String::new();
        reader.read_line(&mut status).map_err(unavailable)?;
        if status.split(' ').nth(1) != Some("200") {
            return Err(unavailable(format!(
                "the change stream answered {}",
                status.trim()
            )));
        }
        for _ in 0..MAX_HEADER_LINES {
            let mut line = String::new();
            reader.read_line(&mut line).map_err(unavailable)?;
            if line.trim().is_empty() {
                return Ok(reader);
            }
        }

        Err(unavailable("the change stream header never ended"))
    }
}

impl Fetch for Daemon {
    fn get(&self, path: &str) -> Result<String, FetchError> {
        let reply = self.call("GET", path)?;

        if reply.status == 200 {
            Ok(reply.body)
        } else {
            Err(failure(reply))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;

    use pretty_assertions::assert_eq;

    use super::*;

    /// Answers each connection with the next canned reply, after reading its request head; returns the heads it saw.
    fn serve(replies: Vec<&'static str>, sock: PathBuf) -> std::thread::JoinHandle<Vec<String>> {
        let listener = UnixListener::bind(sock).expect("binds");

        std::thread::spawn(move || {
            let mut seen = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().expect("accepts");
                seen.push(read_head(&mut stream));
                stream.write_all(reply.as_bytes()).expect("writes");
            }
            seen
        })
    }

    /// The request head the client sent, up to its blank line.
    fn read_head(stream: &mut UnixStream) -> String {
        let mut head = Vec::new();
        let mut byte = [0_u8; 1];
        while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|read| read == 1) {
            head.extend_from_slice(&byte);
        }

        String::from_utf8_lossy(&head).into_owned()
    }

    fn daemon_in(dir: &std::path::Path) -> Daemon {
        Daemon::new(dir.join("s.sock"), Duration::from_secs(2))
    }

    #[test]
    fn a_get_returns_the_body_and_a_failure_keeps_the_servers_error_text() {
        let dir = PathBuf::from("/tmp").join(format!("obg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let server = serve(
            vec![
                "HTTP/1.0 200 OK\r\ncontent-length: 2\r\n\r\n{}",
                "HTTP/1.0 404 Not Found\r\n\r\n{\"error\":\"no view\"}",
            ],
            dir.join("s.sock"),
        );
        let daemon = daemon_in(&dir);

        assert_eq!(daemon.get("/view/worklist"), Ok("{}".to_owned()));
        assert_eq!(
            daemon.get("/view/nope"),
            Err(FetchError::Status {
                status: 404,
                message: "no view".to_owned()
            })
        );
        let seen = server.join().expect("server");
        assert_eq!(
            seen.first().map(String::as_str),
            Some("GET /view/worklist HTTP/1.0\r\nhost: overbridge\r\n\r\n")
        );
    }

    #[test]
    fn a_post_sends_an_empty_body_and_a_missing_server_is_unavailable() {
        let dir = PathBuf::from("/tmp").join(format!("obg-post-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let daemon = daemon_in(&dir);
        assert_eq!(
            daemon
                .post("/refresh/top/w1")
                .map_err(|error| matches!(error, FetchError::Unavailable(_))),
            Err(true)
        );

        let server = serve(vec!["HTTP/1.0 202 Accepted\r\n\r\n"], dir.join("s.sock"));
        assert_eq!(daemon.post("/refresh/top/w1"), Ok(()));
        assert_eq!(
            server.join().expect("server").first().map(String::as_str),
            Some("POST /refresh/top/w1 HTTP/1.0\r\nhost: overbridge\r\ncontent-length: 0\r\n\r\n")
        );
    }

    #[test]
    fn the_change_stream_gives_its_frames_after_the_header() {
        let dir = PathBuf::from("/tmp").join(format!("obg-sse-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let server = serve(
            vec![
                "HTTP/1.0 200 OK\r\ncontent-type: text/event-stream\r\n\r\nevent: changed\ndata: {\"key\":\"worklist\"}\n\n",
            ],
            dir.join("s.sock"),
        );
        let mut reader = daemon_in(&dir).open_events().expect("opens");
        let mut text = String::new();
        reader.read_to_string(&mut text).expect("reads");

        assert_eq!(text, "event: changed\ndata: {\"key\":\"worklist\"}\n\n");
        server.join().expect("server");
    }

    #[test]
    fn a_chunked_or_headerless_reply_is_refused() {
        for raw in [
            "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n",
            "garbage",
        ] {
            let _refused = parse_reply(raw.as_bytes()).unwrap_err();
        }
    }
}
