//! HTTP/1.1 over obd's unix socket, blocking, with no async runtime: one request per connection, `connection: close`.
//!
//! [`exchange`] answers a call whole under [`Limits`]. A caller that streams composes [`connect`], [`send`] and
//! [`receive`] and reads the [`Body`] as it arrives.

mod reply;
mod socket;

use std::fmt;
use std::io::{self, BufReader, Read as _, Write};
use std::path::Path;
use std::time::{Duration, Instant};

pub use reply::{Body, Head, receive};
use socket::Timed;
pub use socket::connect;

/// What one request says. `content-length` follows the headers when there is a body.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: Option<&'a [u8]>,
}

/// Bounds on one [`exchange`].
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The longest the connect, or one read or write, may wait.
    pub idle: Duration,
    /// The longest the whole call may take after it starts; `None` leaves only `idle`.
    pub total: Option<Duration>,
    /// The most bytes of reply, head included, that are read.
    pub max: Option<u64>,
}

/// A reply answered whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub head: Head,
    pub body: Vec<u8>,
}

/// Which half of a call failed.
#[derive(Debug)]
pub enum Failure {
    /// The request did not go out: no server, a refused header or a write that failed.
    Send(io::Error),
    /// The reply did not come in whole.
    Receive(io::Error),
    /// The reply is over [`Limits::max`].
    TooLarge,
}

impl fmt::Display for Failure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Send(error) | Self::Receive(error) => error.fmt(out),
            Self::TooLarge => out.write_str("the reply is too large"),
        }
    }
}

impl std::error::Error for Failure {}

/// Write `request`.
///
/// A line break in the line or a header would smuggle a header or a second request, so it is refused before anything
/// is written.
///
/// # Errors
/// The request holds a line break, or the write fails.
pub fn send(to: &mut impl Write, request: &Request<'_>) -> io::Result<()> {
    refuse_line_breaks(request)?;
    let Request {
        method,
        path,
        headers,
        body,
    } = *request;
    let fields: String = headers
        .iter()
        .flat_map(|(name, value)| [name, ": ", value, "\r\n"])
        .collect();
    let length = body.map_or_else(String::new, |bytes| {
        format!("content-length: {}\r\n", bytes.len())
    });
    let head = format!(
        "{method} {path} HTTP/1.1\r\nhost: overbridge\r\nconnection: close\r\n{fields}{length}\r\n"
    );
    to.write_all(head.as_bytes())?;
    to.write_all(body.unwrap_or_default())
}

fn refuse_line_breaks(request: &Request<'_>) -> io::Result<()> {
    let unsafe_text = |text: &str| text.contains(['\r', '\n']);
    if unsafe_text(request.method)
        || unsafe_text(request.path)
        || request
            .headers
            .iter()
            .any(|(name, value)| unsafe_text(name) || unsafe_text(value))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a line break in the request",
        ));
    }

    Ok(())
}

/// Send `request` to the socket at `sock` and read the whole reply.
///
/// # Errors
/// See [`Failure`].
pub fn exchange(sock: &Path, request: &Request<'_>, limits: Limits) -> Result<Response, Failure> {
    // refused before the connect, so a bad request never reaches the server
    refuse_line_breaks(request).map_err(Failure::Send)?;
    let deadline = limits.total.map(deadline_after);
    let stream = connect(sock, limits.idle).map_err(Failure::Send)?;
    let mut timed = Timed::new(stream, limits.idle, deadline);
    send(&mut timed, request).map_err(Failure::Send)?;
    // one byte past the cap tells a reply at the cap from one over it
    let cap = limits.max.map_or(u64::MAX, |max| max.saturating_add(1));
    let mut capped = timed.take(cap);
    let answer = whole(BufReader::new(&mut capped));
    if limits.max.is_some() && capped.limit() == 0 {
        return Err(Failure::TooLarge);
    }

    answer.map_err(Failure::Receive)
}

fn whole(source: impl io::BufRead) -> io::Result<Response> {
    let (head, mut body) = receive(source)?;
    let mut bytes = Vec::new();
    body.read_to_end(&mut bytes)?;

    Ok(Response { head, body: bytes })
}

/// `span` from now; an unrepresentable instant is now, so the wait is over at once.
fn deadline_after(span: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(span).unwrap_or(now)
}

#[cfg(test)]
mod tests;
