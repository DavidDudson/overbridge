use std::io::{Cursor, ErrorKind};
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread::JoinHandle;

use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

fn read_all(raw: &[u8]) -> io::Result<(u16, String)> {
    let got = whole(Cursor::new(raw))?;

    Ok((
        got.head.status,
        String::from_utf8_lossy(&got.body).into_owned(),
    ))
}

#[rstest]
#[case::length(
    b"HTTP/1.1 202 Accepted\r\ncontent-length: 2\r\n\r\nokTRAILING",
    202,
    "ok"
)]
#[case::empty(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n", 200, "")]
#[case::until_close(b"HTTP/1.1 409 Conflict\r\n\r\n{\"e\":1}", 409, "{\"e\":1}")]
#[case::chunked(
    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;ext=1\r\nde\r\n0\r\n\r\n",
    200,
    "abcde"
)]
#[case::chunk_in_hex(
    b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\na\r\n0123456789\r\n0\r\n\r\n",
    200,
    "0123456789"
)]
#[case::trailers(
    b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\nx: y\r\n\r\n",
    200,
    "abc"
)]
#[case::chunked_over_length(
    b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\ncontent-length: 1\r\n\r\n3\r\nabc\r\n0\r\n\r\n",
    200,
    "abc"
)]
fn a_reply_is_read_by_its_framing(#[case] raw: &[u8], #[case] status: u16, #[case] body: &str) {
    assert_eq!(read_all(raw).unwrap(), (status, body.to_owned()));
}

#[rstest]
#[case::nothing(b"")]
#[case::no_end_of_head(b"HTTP/1.1 200 OK\r\n")]
#[case::no_status(b"garbage\r\n\r\n")]
#[case::short_length(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort")]
#[case::short_chunk(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\nab")]
#[case::bad_size(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\nzz\r\n")]
#[case::no_last_line(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n")]
#[case::long_chunk(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabcXX0\r\n\r\n")]
#[case::cut_trailer(
    b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\nx: y\r\n"
)]
fn a_reply_cut_short_or_malformed_is_an_error(#[case] raw: &[u8]) {
    let _error = read_all(raw).unwrap_err();
}

#[rstest]
#[case::get(
    None,
    "GET /a HTTP/1.1\r\nhost: overbridge\r\nconnection: close\r\nx-v: 1\r\n\r\n"
)]
#[case::body(
    Some("hi"),
    "GET /a HTTP/1.1\r\nhost: overbridge\r\nconnection: close\r\nx-v: 1\r\ncontent-length: 2\r\n\r\nhi"
)]
fn a_request_is_written_with_its_headers_and_length(
    #[case] body: Option<&str>,
    #[case] want: &str,
) {
    let mut out = Vec::new();
    let request = Request {
        method: "GET",
        path: "/a",
        headers: &[("x-v", "1")],
        body: body.map(str::as_bytes),
    };

    send(&mut out, &request).unwrap();

    assert_eq!(String::from_utf8(out).unwrap(), want);
}

#[rstest]
#[case::method("GET\n", "/", "1")]
#[case::path("GET", "/a\r\nx: y", "1")]
#[case::header("GET", "/", "1\r\nx: y")]
fn a_line_break_in_a_request_writes_nothing(
    #[case] method: &str,
    #[case] path: &str,
    #[case] value: &str,
) {
    let mut out = Vec::new();
    let request = Request {
        method,
        path,
        headers: &[("x-v", value)],
        body: None,
    };

    let refused = send(&mut out, &request).map_err(|error| error.kind());

    assert_eq!((refused, out), (Err(ErrorKind::InvalidInput), Vec::new()));
}

#[test]
fn a_streamed_chunk_arrives_before_the_reply_ends() {
    let (ours, mut peer) = UnixStream::pair().unwrap();
    peer.write_all(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc")
        .unwrap();
    let (_head, mut body) = receive(BufReader::new(ours)).unwrap();
    let mut buf = [0_u8; 16];

    let first = body.read(&mut buf).unwrap();
    assert_eq!(buf.get(..first), Some(b"abc".as_slice()));

    peer.write_all(b"\r\n2\r\nde\r\n0\r\n\r\n").unwrap();
    let mut rest = String::new();
    body.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, "de");
}

fn short_tmp() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("oh")
        .tempdir_in("/tmp")
        .unwrap()
}

const GET: Request<'static> = Request {
    method: "GET",
    path: "/",
    headers: &[],
    body: None,
};

fn limits(idle_ms: u64, max: Option<u64>) -> Limits {
    let idle = Duration::from_millis(idle_ms);

    Limits {
        idle,
        total: Some(idle),
        max,
    }
}

/// Answers one call with `reply` once the request's head is in.
fn serve(sock: &Path, reply: &'static str) -> JoinHandle<()> {
    let listener = UnixListener::bind(sock).unwrap();

    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut seen = Vec::new();
        let mut byte = [0_u8; 1];
        while !seen.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|read| read == 1) {
            seen.extend_from_slice(&byte);
        }
        stream.write_all(reply.as_bytes()).unwrap();
    })
}

#[rstest]
#[case::at_the_cap(40, true)]
#[case::over_it(39, false)]
fn a_reply_over_the_cap_is_too_large(#[case] max: u64, #[case] read: bool) {
    let dir = short_tmp();
    let sock = dir.path().join("s.sock");
    // 40 bytes
    let server = serve(&sock, "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok");

    let got = exchange(&sock, &GET, limits(2000, Some(max)));

    assert_eq!(got.is_ok(), read, "{got:?}");
    assert_eq!(matches!(got, Err(Failure::TooLarge)), !read);
    server.join().unwrap();
}

#[test]
fn a_reply_that_never_comes_fails_on_the_receiving_side() {
    let dir = short_tmp();
    let sock = dir.path().join("s.sock");
    let _listening = UnixListener::bind(&sock).unwrap();

    let got = exchange(&sock, &GET, limits(20, None));

    assert!(
        matches!(&got, Err(Failure::Receive(error)) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)),
        "{got:?}"
    );
}

#[test]
fn a_reply_from_a_peer_that_already_closed_is_read_whole() {
    let (ours, mut peer) = UnixStream::pair().unwrap();
    let sent = "x".repeat(3 * 8192);
    peer.set_nonblocking(true).unwrap();
    let count = peer.write(sent.as_bytes()).unwrap();
    drop(peer);
    let limit = Duration::from_millis(500);
    let mut got = Vec::new();

    Timed::new(ours, limit, Some(deadline_after(limit)))
        .read_to_end(&mut got)
        .unwrap();

    assert_eq!(got.len(), count);
}

#[test]
fn a_full_accept_backlog_fails_and_the_call_returns() {
    use rustix::io::ioctl_fionbio;
    use rustix::net::{AddressFamily, SocketAddrUnix, SocketType, bind, listen, socket};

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
        if rustix::net::connect(&item, &addr).is_ok() {
            held.push(item);
        }
    }
    assert!(held.len() < 8, "the backlog filled up");

    let got = exchange(&sock, &GET, limits(50, None));

    assert!(matches!(got, Err(Failure::Send(_))), "{got:?}");
}

#[test]
fn a_peer_that_drains_slowly_cannot_stretch_an_upload_past_the_deadline() {
    let dir = short_tmp();
    let sock = dir.path().join("s.sock");
    let listener = UnixListener::bind(&sock).unwrap();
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
        got
    });
    let body = vec![b'x'; 16 * 1024 * 1024];
    let upload = Request {
        method: "POST",
        body: Some(&body),
        ..GET
    };

    // 16 MiB at 64 KiB per 30 ms would take seconds; the deadline ends it first
    let got = exchange(&sock, &upload, limits(50, None));

    assert!(matches!(got, Err(Failure::Send(_))), "{got:?}");
    assert!(
        peer.join().unwrap() < body.len(),
        "the upload was cut short"
    );
}
