//! Requests are HTTP/1.0, so a reply is never chunked and ends when the server closes. Everything here blocks, so it runs on a
//! worker thread (`worker.rs`), never the window's. Every call is bounded: socket read and write timeouts cap idle time, and
//! a reply has a maximum size.

use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ob_gui_views::{Fetch, FetchError};
use serde::Deserialize;

/// A view is a few kilobytes, so a larger reply is a fault.
const MAX_REPLY: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) body: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Daemon {
    sock: PathBuf,
    timeout: Duration,
    down: Arc<AtomicBool>,
}

fn unavailable(error: impl std::fmt::Display) -> FetchError {
    FetchError::Unavailable(error.to_string())
}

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

/// obd answers a path it has no service for with a bare 404 `not found` (an older build, or one still starting); a view's own
/// 404 says what is missing.
fn explain(status: u16, message: String) -> String {
    if status == 404 && message == "not found" {
        "the running server has no such route (an older build, or still starting); restart it"
            .to_owned()
    } else {
        message
    }
}

fn failure(reply: Reply) -> FetchError {
    let message =
        serde_json::from_str::<ErrorBody>(&reply.body).map_or(reply.body, |parsed| parsed.error);

    FetchError::Status {
        status: reply.status,
        message: explain(reply.status, message),
    }
}

impl Daemon {
    pub(crate) fn new(sock: PathBuf, timeout: Duration) -> Self {
        Self {
            sock,
            timeout,
            down: Arc::default(),
        }
    }

    pub(crate) fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::Relaxed);
    }

    pub(crate) fn is_down(&self) -> bool {
        self.down.load(Ordering::Relaxed)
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

    pub(crate) fn call(&self, method: &str, path: &str) -> Result<Reply, FetchError> {
        self.call_with(method, path, "")
    }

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

    /// The server answers with a 2xx.
    pub(crate) fn post(&self, path: &str) -> Result<(), FetchError> {
        let reply = self.call("POST", path)?;

        if (200..300).contains(&reply.status) {
            Ok(())
        } else {
            Err(failure(reply))
        }
    }

    pub(crate) fn within(&self, limit: Duration) -> Self {
        Self::new(self.sock.clone(), limit)
    }
    pub(crate) fn sock(&self) -> &std::path::Path {
        &self.sock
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

    /// Returns the request heads it saw.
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
    fn the_bare_router_404_says_the_route_is_missing() {
        let bare = failure(Reply {
            status: 404,
            body: r#"{"error":"not found"}"#.to_owned(),
        });
        let own = failure(Reply {
            status: 404,
            body: r#"{"error":"no workspace w9"}"#.to_owned(),
        });

        assert_eq!(
            (bare.to_string(), own.to_string()),
            (
                "Server answered 404: the running server has no such route (an older build, or still starting); restart it"
                    .to_owned(),
                "Server answered 404: no workspace w9".to_owned()
            )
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
    fn a_chunked_or_headerless_reply_is_refused() {
        for raw in [
            "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n",
            "garbage",
        ] {
            let _refused = parse_reply(raw.as_bytes()).unwrap_err();
        }
    }
}
