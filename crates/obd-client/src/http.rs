//! A just-enough HTTP/1.1 client for the server's unix socket: one request, `connection: close`, read to the end.

use std::fmt::Write as _;
use std::io::{ErrorKind, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use ob_daemon_proto::wire::Reply;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

/// How much of a reply is read before giving up on it.
const MAX_REPLY: usize = 4 * 1024 * 1024;
/// How far past its timeout a call may run: a socket timeout is idle time, the deadline is the total.
const DEADLINE_SLACK: Duration = Duration::from_millis(200);

/// What `encodeURIComponent` leaves alone besides letters and digits: `-_.!~*'()`.
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

/// Like `encodeURIComponent`.
#[must_use]
pub fn encode_component(text: &str) -> String {
    utf8_percent_encode(text, COMPONENT).to_string()
}

/// What one request says: the line, the headers and the body.
pub(crate) struct Call<'a> {
    pub(crate) method: &'a str,
    pub(crate) path: &'a str,
    pub(crate) headers: &'a [(&'a str, String)],
    pub(crate) body: Option<&'a str>,
}

pub(crate) fn request(sock: &Path, call: &Call<'_>, timeout: Duration) -> Option<Reply> {
    let Call {
        method,
        path,
        headers,
        body,
    } = *call;
    // a header value with a line break would smuggle a header or a second request
    let unsafe_text = |text: &str| text.contains(['\r', '\n']);
    if unsafe_text(method)
        || unsafe_text(path)
        || headers
            .iter()
            .any(|(key, value)| unsafe_text(key) || unsafe_text(value))
    {
        return None;
    }
    let deadline = deadline_after(timeout.saturating_add(DEADLINE_SLACK));
    let mut stream = connect(sock, timeout)?;

    let mut head = format!("{method} {path} HTTP/1.1\r\nhost: overbridge\r\nconnection: close\r\n");
    for (key, value) in headers {
        let _written = write!(head, "{key}: {value}\r\n").is_ok();
    }
    if let Some(right) = body {
        let _written = write!(
            head,
            "content-type: application/json\r\ncontent-length: {}\r\n",
            right.len()
        )
        .is_ok();
    }
    head.push_str("\r\n");
    write_by(&mut stream, head.as_bytes(), deadline, timeout)?;
    if let Some(right) = body {
        write_by(&mut stream, right.as_bytes(), deadline, timeout)?;
    }

    parse(&read_by(&mut stream, deadline, timeout)?)
}

fn read_by(stream: &mut UnixStream, deadline: Instant, timeout: Duration) -> Option<Vec<u8>> {
    let mut raw = Vec::new();
    let mut buf = [0_u8; 8192];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        match stream.set_read_timeout(Some(left.min(timeout).max(Duration::from_millis(1)))) {
            Err(err) if err.kind() != ErrorKind::InvalidInput => return None,
            Ok(()) | Err(_) => {}
        }
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(count) => {
                raw.extend_from_slice(buf.get(..count)?);
                if raw.len() > MAX_REPLY {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    Some(raw)
}

/// The most one write call is given, so the deadline is looked at between pieces.
const WRITE_CHUNK: usize = 16 * 1024;

/// Write all of `bytes`, each partial write under what is left of `deadline`: a socket timeout is idle time, so a peer
/// that drains a little at a time would otherwise stretch the call without bound.
fn write_by(
    stream: &mut UnixStream,
    mut bytes: &[u8],
    deadline: Instant,
    timeout: Duration,
) -> Option<()> {
    while !bytes.is_empty() {
        let left = deadline.checked_duration_since(Instant::now())?;
        stream
            .set_write_timeout(Some(left.min(timeout).max(Duration::from_millis(1))))
            .ok()?;
        // one call may run on for as long as the peer keeps making room, so each is a small piece
        match stream.write(bytes.get(..bytes.len().min(WRITE_CHUNK))?) {
            Ok(0) => return None,
            Ok(count) => bytes = bytes.get(count..)?,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(())
}

/// How long to wait before asking a full accept backlog again.
const CONNECT_RETRY: Duration = Duration::from_millis(2);

/// Connect, giving up after `timeout`. std's `connect` blocks while the server's accept backlog is full and cannot be
/// cancelled, so this connects without blocking and asks again until the deadline: nothing is left running behind a call.
fn connect(sock: &Path, timeout: Duration) -> Option<UnixStream> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::io::{Errno, FdFlags, fcntl_setfd, ioctl_fionbio};
    use rustix::net::{AddressFamily, SocketAddrUnix, SocketType, connect, socket};

    let addr = SocketAddrUnix::new(sock).ok()?;
    // `SocketFlags::CLOEXEC` and `NONBLOCK` do not exist on macOS, so the flags are set after `socket`
    let fd = socket(AddressFamily::UNIX, SocketType::STREAM, None).ok()?;
    fcntl_setfd(&fd, FdFlags::CLOEXEC).ok()?;
    ioctl_fionbio(&fd, true).ok()?;
    let end = deadline_after(timeout);
    loop {
        match connect(&fd, &addr) {
            Ok(()) => break,
            // a full backlog leaves no connection pending, so ask again; an empty poll is the pause
            Err(Errno::AGAIN | Errno::INTR) => {
                let left = end.checked_duration_since(Instant::now())?;
                let pause = left.min(CONNECT_RETRY);
                let wait = Timespec {
                    tv_sec: 0,
                    tv_nsec: i64::from(pause.subsec_nanos()),
                };
                let _ready = poll(&mut [], Some(&wait)).is_ok();
            }
            // a connect still under way finishes when the socket turns writable
            Err(Errno::INPROGRESS) => {
                let left = end.checked_duration_since(Instant::now())?;
                let wait = Timespec {
                    tv_sec: i64::try_from(left.as_secs()).ok()?,
                    tv_nsec: i64::from(left.subsec_nanos()),
                };
                let mut fds = [PollFd::new(&fd, PollFlags::OUT)];
                if poll(&mut fds, Some(&wait)).ok()? == 0 {
                    return None;
                }
                break;
            }
            Err(_) => return None,
        }
    }
    let stream = UnixStream::from(fd);
    stream.set_nonblocking(false).ok()?;
    Some(stream)
}

/// `span` from now; an unrepresentable instant is now, so the wait is over at once.
fn deadline_after(span: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(span).unwrap_or(now)
}

fn parse(raw: &[u8]) -> Option<Reply> {
    let split = raw.windows(4).position(|item| item == b"\r\n\r\n")?;
    let head = std::str::from_utf8(raw.get(..split)?).ok()?;
    let rest = raw.get(split.saturating_add(4)..)?;
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split(' ').nth(1)?.parse::<u16>().ok()?;
    let (chunked, length) = framing(lines);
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

/// Whether the headers say the body is chunked, and the last `content-length` they give.
fn framing<'a>(lines: impl Iterator<Item = &'a str>) -> (bool, Option<usize>) {
    let mut chunked = false;
    let mut length = None;
    for (key, value) in lines.filter_map(|line| line.split_once(':')) {
        if key.eq_ignore_ascii_case("transfer-encoding")
            && value.trim().eq_ignore_ascii_case("chunked")
        {
            chunked = true;
        } else if key.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    (chunked, length)
}

/// Skip the optional trailers and the empty line that ends a chunked message; `None` when it is cut short.
fn skip_trailers(mut rest: &[u8]) -> Option<()> {
    loop {
        let eol = rest.windows(2).position(|item| item == b"\r\n")?;
        let line = rest.get(..eol)?;
        rest = rest.get(eol.saturating_add(2)..)?;
        if line.is_empty() {
            return Some(());
        }
    }
}

fn dechunk(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = rest.windows(2).position(|item| item == b"\r\n")?;
        let size = usize::from_str_radix(
            std::str::from_utf8(rest.get(..eol)?)
                .ok()?
                .split(';')
                .next()?
                .trim(),
            16,
        )
        .ok()?;
        rest = rest.get(eol.saturating_add(2)..)?;
        if size == 0 {
            skip_trailers(rest)?;
            return Some(out);
        }
        out.extend_from_slice(rest.get(..size)?);
        rest = rest.get(size..)?.strip_prefix(b"\r\n")?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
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
    #[case(
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\nx: y\r\n\r\n",
        200,
        "abc"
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

    fn short_tmp() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("oh")
            .tempdir_in("/tmp")
            .unwrap()
    }

    #[test]
    fn a_reply_from_a_peer_that_already_closed_is_read_whole() {
        let (mut ours, mut peer) = UnixStream::pair().unwrap();
        let sent = "x".repeat(3 * 8192);
        peer.set_nonblocking(true).unwrap();
        let count = peer.write(sent.as_bytes()).unwrap();
        drop(peer);

        let limit = Duration::from_millis(500);
        let got = read_by(&mut ours, deadline_after(limit), limit);

        assert_eq!(got.map(|raw| raw.len()), Some(count));
    }

    #[test]
    fn a_full_accept_backlog_is_none_and_the_call_returns() {
        use rustix::io::ioctl_fionbio;
        use rustix::net::{
            AddressFamily, SocketAddrUnix, SocketType, bind, connect, listen, socket,
        };

        let dir = short_tmp();
        let sock = dir.path().join("s.sock");
        let addr = SocketAddrUnix::new(&sock).unwrap();
        let listener = socket(AddressFamily::UNIX, SocketType::STREAM, None).unwrap();
        bind(&listener, &addr).unwrap();
        listen(&listener, 0).unwrap();
        let mut held = Vec::new();
        for _ in 0..8 {
            let item = socket(AddressFamily::UNIX, SocketType::STREAM, None).unwrap();
            ioctl_fionbio(&item, true).unwrap();
            if connect(&item, &addr).is_ok() {
                held.push(item);
            }
        }
        assert!(held.len() < 8, "the backlog filled up");

        assert_eq!(
            request(
                &sock,
                &Call {
                    method: "GET",
                    path: "/",
                    headers: &[],
                    body: None
                },
                Duration::from_millis(50)
            ),
            None
        );
    }

    #[test]
    fn a_peer_that_drains_slowly_cannot_stretch_an_upload_past_the_deadline() {
        let dir = short_tmp();
        let sock = dir.path().join("s.sock");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let peer = std::thread::spawn(move || {
            let (mut text, _) = listener.accept().unwrap();
            let mut buf = vec![0_u8; 64 * 1024];
            let mut got = 0;
            while let Ok(count @ 1..) = text.read(&mut buf) {
                got += count;
                // a slow reader is the case under test; each read is quicker than the idle timeout
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the peer must drain slower than the sender can fill the socket"
                )]
                std::thread::sleep(Duration::from_millis(30));
            }
            let _written = text
                .write_all(b"HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\n\r\n")
                .is_ok();
            got
        });
        let body = "x".repeat(16 * 1024 * 1024);

        // 16 MiB at 64 KiB per 30 ms would take seconds and then be answered; the deadline ends it first
        assert_eq!(
            request(
                &sock,
                &Call {
                    method: "POST",
                    path: "/",
                    headers: &[],
                    body: Some(&body)
                },
                Duration::from_millis(50)
            ),
            None
        );
        assert!(
            peer.join().unwrap() < body.len(),
            "the upload was cut short"
        );
    }

    #[rstest]
    #[case(b"")]
    #[case(b"HTTP/1.1 200 OK\r\n")]
    #[case(b"garbage\r\n\r\n")]
    #[case(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort")]
    #[case(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\nab")]
    #[case(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n")]
    #[case(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabcXX0\r\n\r\n")]
    #[case(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\nx: y\r\n")]
    fn refuses_a_reply_cut_short_or_malformed(#[case] raw: &[u8]) {
        assert_eq!(parse(raw), None);
    }
}
