//! The socket half: connect to `GET /events` with the feed's `Last-Event-ID` and read frames until the stream ends.
//!
//! Blocking, no runtime: a frontend runs it on its own thread and reconnects after `Backoff::wait` when it returns.

use std::io::{self, BufRead, BufReader, Read, Write as _};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::feed::{Feed, Update};
use crate::frame::Frames;

/// `min`, doubling per failure up to `max`, back to `min` after a stream opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    min: Duration,
    max: Duration,
    next: Duration,
}

impl Backoff {
    #[must_use]
    pub const fn new(min: Duration, max: Duration) -> Self {
        Self {
            min,
            max,
            next: min,
        }
    }

    pub fn wait(&mut self) -> Duration {
        let wait = self.next;
        self.next = self.next.saturating_mul(2).min(self.max);

        wait
    }

    pub const fn reset(&mut self) {
        self.next = self.min;
    }
}

#[derive(Debug, Default)]
struct Held {
    cut: bool,
    stream: Option<UnixStream>,
}

/// Ends a [`follow`] from another thread, one blocked in a read too. It stays cut.
#[derive(Debug, Clone, Default)]
pub struct Cut(Arc<Mutex<Held>>);

impl Cut {
    pub fn cut(&self) {
        let mut held = self.held();
        held.cut = true;
        if let Some(stream) = held.stream.take() {
            stream.shutdown(Shutdown::Both).unwrap_or_default();
        }
    }

    #[must_use]
    pub fn is_cut(&self) -> bool {
        self.held().cut
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn hold(&self, stream: &UnixStream) -> io::Result<()> {
        let clone = stream.try_clone()?;
        let mut held = self.held();
        let ended = if held.cut {
            clone.shutdown(Shutdown::Both)
        } else {
            held.stream = Some(clone);
            Ok(())
        };
        drop(held);

        ended
    }

    /// The clone would keep a finished stream open.
    fn release(&self) {
        self.held().stream = None;
    }
}

/// `headers` is more header lines, each ending in `\r\n` (the version headers).
#[must_use]
pub fn request(feed: &Feed, headers: &str) -> String {
    let resume = feed
        .resume_id()
        .map_or_else(String::new, |id| format!("last-event-id: {id}\r\n"));

    format!(
        "GET /events HTTP/1.1\r\nhost: obd\r\naccept: text/event-stream\r\n{headers}{resume}\r\n"
    )
}

/// Only a 200 opens the stream.
fn read_header(reader: &mut impl BufRead) -> io::Result<()> {
    let mut status = String::new();
    reader.read_line(&mut status)?;
    if status.split(' ').nth(1) != Some("200") {
        return Err(io::Error::other(format!("events: {}", status.trim_end())));
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim_end().is_empty() {
            return Ok(());
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Settings<'a> {
    /// Each ends in `\r\n`.
    pub headers: &'a str,
    /// The daemon sends a heartbeat every 15 s, so a few times that; past it the stream is broken.
    pub idle: Duration,
    /// Ends the stream early from another thread.
    pub cut: Option<&'a Cut>,
}

/// `Ok` when the daemon closes it, `Err` when it cannot open or breaks. `opened` runs once the header is read, to reset the backoff.
///
/// # Errors
/// The socket cannot be reached, answers other than 200, or breaks.
pub fn follow(
    sock: &Path,
    feed: &mut Feed,
    link: &Settings<'_>,
    opened: &mut dyn FnMut(),
    on_update: &mut dyn FnMut(Update),
) -> io::Result<()> {
    let stream = UnixStream::connect(sock)?;
    if let Some(cut) = link.cut {
        cut.hold(&stream)?;
    }
    let ended = read_stream(stream, feed, link, opened, on_update);
    if let Some(cut) = link.cut {
        cut.release();
    }

    ended
}

fn read_stream(
    mut stream: UnixStream,
    feed: &mut Feed,
    link: &Settings<'_>,
    opened: &mut dyn FnMut(),
    on_update: &mut dyn FnMut(Update),
) -> io::Result<()> {
    stream.set_read_timeout(Some(link.idle))?;
    stream.write_all(request(feed, link.headers).as_bytes())?;
    let mut reader = BufReader::new(stream);
    read_header(&mut reader)?;
    opened();

    pump(&mut reader, feed, on_update)
}

/// # Errors
/// The reader breaks.
pub fn pump(
    reader: &mut impl Read,
    feed: &mut Feed,
    on_update: &mut dyn FnMut(Update),
) -> io::Result<()> {
    let mut frames = Frames::new();
    let mut buf = [0_u8; 4096];
    loop {
        let count = reader.read(&mut buf)?;
        let Some(chunk) = buf.get(..count).filter(|chunk| !chunk.is_empty()) else {
            return Ok(());
        };
        for frame in frames.push(chunk) {
            if let Some(update) = feed.apply(&frame) {
                on_update(update);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_wait_doubles_to_the_cap_and_starts_over_after_an_open() {
        let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(5));
        let waits: Vec<u64> = (0..5).map(|_| backoff.wait().as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 5, 5]);

        backoff.reset();
        assert_eq!(backoff.wait(), Duration::from_secs(1));
    }

    #[test]
    fn the_request_resumes_only_when_the_feed_can() {
        let mut feed = Feed::new();
        assert_eq!(
            request(&feed, "x-v: 1\r\n"),
            "GET /events HTTP/1.1\r\nhost: obd\r\naccept: text/event-stream\r\nx-v: 1\r\n\r\n"
        );

        pump(
            &mut b"event: changed\nid: 5\ndata: {\"key\":\"a\",\"seq\":5}\n\n".as_slice(),
            &mut feed,
            &mut |_| {},
        )
        .unwrap();
        assert!(request(&feed, "").contains("last-event-id: 5\r\n\r\n"));
    }

    #[test]
    fn only_a_200_opens_the_stream() {
        read_header(&mut b"HTTP/1.1 200 OK\r\nx: y\r\n\r\nbody".as_slice()).unwrap();
        let err = read_header(&mut b"HTTP/1.1 409 Conflict\r\n\r\n".as_slice()).unwrap_err();
        assert_eq!(err.to_string(), "events: HTTP/1.1 409 Conflict");
    }
}
