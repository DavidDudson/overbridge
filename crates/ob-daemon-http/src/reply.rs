//! The reply: its status line and headers, and a body reader that removes the framing.

use std::io::{self, BufRead, Read};

/// The status line and headers of a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub status: u16,
    /// Names and trimmed values, in the order sent.
    pub headers: Vec<(String, String)>,
}

impl Head {
    /// The last value of `name`, matched without case.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .rev()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn framing(&self) -> State {
        let chunked = self
            .header("transfer-encoding")
            .is_some_and(|value| value.eq_ignore_ascii_case("chunked"));
        if chunked {
            return State::Size;
        }
        match self
            .header("content-length")
            .and_then(|value| value.parse().ok())
        {
            Some(0) => State::Done,
            Some(length) => State::Length(length),
            None => State::UntilClose,
        }
    }
}

/// Where the reader is in the body.
#[derive(Debug, Clone, Copy)]
enum State {
    /// Bytes left of a `content-length` body.
    Length(u64),
    /// At a chunk's size line.
    Size,
    /// Bytes left of the current chunk.
    Data(u64),
    /// At the line break that ends a chunk.
    DataEnd,
    UntilClose,
    Done,
}

/// The body of a reply: ended where the framing says, with chunk framing removed. A body cut short of its framing is an
/// [`io::ErrorKind::UnexpectedEof`].
#[derive(Debug)]
pub struct Body<Source> {
    source: Source,
    state: State,
}

/// Read a reply's head; the body is left to read.
///
/// # Errors
/// The source breaks, ends inside the head or gives no status.
pub fn receive<Source: BufRead>(mut source: Source) -> io::Result<(Head, Body<Source>)> {
    let no_end = || invalid("the reply has no end of header");
    let status = line(&mut source)?
        .ok_or_else(no_end)?
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| invalid("the reply has no status"))?;
    let mut headers = Vec::new();
    loop {
        let text = line(&mut source)?.ok_or_else(no_end)?;
        if text.is_empty() {
            break;
        }
        if let Some((name, value)) = text.split_once(':') {
            headers.push((name.to_owned(), value.trim().to_owned()));
        }
    }
    let head = Head { status, headers };
    let state = head.framing();

    Ok((head, Body { source, state }))
}

/// One line without its ending; `None` when the source ends before the line does.
fn line(source: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut text = String::new();
    source.read_line(&mut text)?;

    Ok(text
        .strip_suffix('\n')
        .map(|rest| rest.strip_suffix('\r').unwrap_or(rest).to_owned()))
}

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn cut_short() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "the reply is cut short")
}

impl<Source: BufRead> Body<Source> {
    fn required_line(&mut self) -> io::Result<String> {
        line(&mut self.source)?.ok_or_else(cut_short)
    }

    /// Read the line break that ends a chunk.
    fn end_chunk(&mut self) -> io::Result<State> {
        if self.required_line()?.is_empty() {
            Ok(State::Size)
        } else {
            Err(invalid("a chunk runs past its size"))
        }
    }

    /// The next chunk, or the end after the last chunk's optional trailers and empty line.
    fn next_chunk(&mut self) -> io::Result<State> {
        let text = self.required_line()?;
        let size = text.split(';').next().unwrap_or_default().trim();
        let size = u64::from_str_radix(size, 16).map_err(|_bad| invalid("a bad chunk size"))?;
        if size > 0 {
            return Ok(State::Data(size));
        }
        while !self.required_line()?.is_empty() {}

        Ok(State::Done)
    }

    /// Read at most `left` bytes into `buf`, giving the count and what is still left; the source may not end first.
    fn read_within(&mut self, buf: &mut [u8], left: u64) -> io::Result<(usize, u64)> {
        let want = usize::try_from(left).map_or(buf.len(), |left| left.min(buf.len()));
        let window = buf.get_mut(..want).unwrap_or_default();
        match self.source.read(window)? {
            0 => Err(cut_short()),
            count => Ok((
                count,
                left.saturating_sub(u64::try_from(count).unwrap_or(u64::MAX)),
            )),
        }
    }
}

impl<Source: BufRead> Read for Body<Source> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            match self.state {
                State::Done => return Ok(0),
                State::UntilClose => return self.source.read(buf),
                State::Length(left) => {
                    let (count, rest) = self.read_within(buf, left)?;
                    self.state = match rest {
                        0 => State::Done,
                        more => State::Length(more),
                    };

                    return Ok(count);
                }
                State::Data(left) => {
                    let (count, rest) = self.read_within(buf, left)?;
                    // the chunk's line break is read on the next call, so these bytes are not held back for it
                    self.state = match rest {
                        0 => State::DataEnd,
                        more => State::Data(more),
                    };

                    return Ok(count);
                }
                State::Size => self.state = self.next_chunk()?,
                State::DataEnd => self.state = self.end_chunk()?,
            }
        }
    }
}
