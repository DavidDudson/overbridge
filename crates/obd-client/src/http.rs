//! A just-enough HTTP/1.1 client for the server's unix socket: one request, `connection: close`, read to the end.

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use obd::handler::Reply;

/// How much of a reply is read before giving up on it.
const MAX_REPLY: usize = 4 * 1024 * 1024;
/// How far past its timeout a call may run: a socket timeout is idle time, the deadline is the total.
const DEADLINE_SLACK: Duration = Duration::from_millis(200);

/// Like `encodeURIComponent`.
pub(crate) fn encode_component(s: &str) -> String {
    s.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _written = write!(out, "%{b:02X}").is_ok();
        }
        out
    })
}

pub(crate) fn request(
    sock: &Path,
    method: &str,
    path: &str,
    headers: &[(&str, String)],
    body: Option<&str>,
    timeout: Duration,
) -> Option<Reply> {
    // a header value with a line break would smuggle a header or a second request
    let unsafe_text = |s: &str| s.contains(['\r', '\n']);
    if unsafe_text(method)
        || unsafe_text(path)
        || headers
            .iter()
            .any(|(k, v)| unsafe_text(k) || unsafe_text(v))
    {
        return None;
    }
    let deadline = Instant::now() + timeout + DEADLINE_SLACK;
    let mut stream = connect(sock, timeout)?;
    stream.set_write_timeout(Some(timeout)).ok()?;

    let mut head = format!("{method} {path} HTTP/1.1\r\nhost: overbridge\r\nconnection: close\r\n");
    for (k, v) in headers {
        let _written = write!(head, "{k}: {v}\r\n").is_ok();
    }
    if let Some(b) = body {
        let _written = write!(
            head,
            "content-type: application/json\r\ncontent-length: {}\r\n",
            b.len()
        )
        .is_ok();
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).ok()?;
    if let Some(b) = body {
        stream.write_all(b.as_bytes()).ok()?;
    }

    let mut raw = Vec::new();
    let mut buf = [0_u8; 8192];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        stream
            .set_read_timeout(Some(left.min(timeout).max(Duration::from_millis(1))))
            .ok()?;
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(buf.get(..n)?);
                if raw.len() > MAX_REPLY {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    parse(&raw)
}

/// Connect, giving up after `timeout`: `UnixStream::connect` blocks while the server's accept backlog is full, and std
/// has no connect timeout. The thread that is still connecting then ends on its own, when the connect returns.
fn connect(sock: &Path, timeout: Duration) -> Option<UnixStream> {
    let (tx, rx) = std::sync::mpsc::channel();
    let sock = sock.to_path_buf();
    std::thread::spawn(move || {
        let _sent = tx.send(UnixStream::connect(sock)).is_ok();
    });
    rx.recv_timeout(timeout).ok()?.ok()
}

fn parse(raw: &[u8]) -> Option<Reply> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(raw.get(..split)?).ok()?;
    let rest = raw.get(split + 4..)?;
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split(' ').nth(1)?.parse::<u16>().ok()?;
    let mut chunked = false;
    let mut length = None;
    for (k, v) in lines.filter_map(|l| l.split_once(':')) {
        if k.eq_ignore_ascii_case("transfer-encoding") && v.trim().eq_ignore_ascii_case("chunked") {
            chunked = true;
        } else if k.eq_ignore_ascii_case("content-length") {
            length = v.trim().parse::<usize>().ok();
        }
    }
    let body = if chunked {
        dechunk(rest)?
    } else if let Some(len) = length {
        // a reply cut short by a crash is not a reply
        rest.get(..len)?.to_vec()
    } else {
        rest.to_vec()
    };
    Some(Reply {
        status,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn dechunk(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = rest.windows(2).position(|w| w == b"\r\n")?;
        let size = usize::from_str_radix(
            std::str::from_utf8(rest.get(..eol)?)
                .ok()?
                .split(';')
                .next()?
                .trim(),
            16,
        )
        .ok()?;
        rest = rest.get(eol + 2..)?;
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(rest.get(..size)?);
        rest = rest.get(size + 2..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case("ws1", "ws1")]
    #[case("a b", "a%20b")]
    #[case("feat/x?y", "feat%2Fx%3Fy")]
    #[case("it's (ok)!~*.-_", "it's%20(ok)!~*.-_")]
    #[case("é", "%C3%A9")]
    fn encodes_like_encode_uri_component(#[case] input: &str, #[case] want: &str) {
        assert_eq!(encode_component(input), want);
    }

    #[rstest]
    #[case(b"HTTP/1.1 202 Accepted\r\ncontent-length: 2\r\n\r\nok", 202, "ok")]
    #[case(b"HTTP/1.1 409 Conflict\r\n\r\n{\"e\":1}", 409, "{\"e\":1}")]
    #[case(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nokTRAILING", 200, "ok")]
    #[case(
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n",
        200,
        "abcde"
    )]
    fn parses_replies(#[case] raw: &[u8], #[case] status: u16, #[case] body: &str) {
        assert_eq!(
            parse(raw),
            Some(Reply {
                status,
                body: body.to_owned()
            })
        );
    }

    #[rstest]
    #[case(b"")]
    #[case(b"HTTP/1.1 200 OK\r\n")]
    #[case(b"garbage\r\n\r\n")]
    #[case(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort")]
    #[case(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\nab")]
    fn refuses_a_reply_cut_short_or_malformed(#[case] raw: &[u8]) {
        assert_eq!(parse(raw), None);
    }
}
