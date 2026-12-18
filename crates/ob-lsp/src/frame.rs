//! JSON-RPC framing for a language server's stdio: a `Content-Length` header, a blank line, then the body.

use thiserror::Error;

/// The largest body a frame may announce. A server that announces more is broken or hostile; the decoder refuses it instead of
/// buffering without bound.
const MAX_BODY: usize = 64 * 1024 * 1024;

/// The header and body are split by this byte sequence.
const HEADER_END: &[u8] = b"\r\n\r\n";

/// The header name that carries the body length, compared without case.
const LENGTH_HEADER: &str = "content-length";

/// A frame the decoder cannot read.
#[derive(Debug, Clone, Copy, Error, PartialEq, Eq)]
pub enum FrameError {
    /// The header block has no `Content-Length` line, or its value is not a number.
    #[error("frame header has no usable Content-Length")]
    MissingLength,
    /// The header announces a body over the cap.
    #[error("frame announces {0} bytes, over the cap")]
    TooLong(usize),
    /// The body is not UTF-8.
    #[error("frame body is not UTF-8")]
    NotUtf8,
}

/// One message as bytes on the wire.
#[must_use]
pub fn encode(body: &str) -> Vec<u8> {
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body.as_bytes());

    out
}

/// Collects bytes as they arrive and hands back every whole message.
#[derive(Debug, Default)]
pub struct Decoder {
    buffer: Vec<u8>,
}

impl Decoder {
    /// An empty decoder.
    #[must_use]
    pub const fn new() -> Self {
        Self { buffer: Vec::new() }
    }

    /// Add `bytes` and return the bodies that are now complete, oldest first. A partial frame stays buffered.
    ///
    /// # Errors
    /// A [`FrameError`] when the header is unusable, the body is too long, or it is not UTF-8. The stream is then out of step
    /// and the caller should end the session.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, FrameError> {
        self.buffer.extend_from_slice(bytes);
        let mut messages = Vec::new();

        while let Some(message) = self.take_one()? {
            messages.push(message);
        }

        Ok(messages)
    }

    fn take_one(&mut self) -> Result<Option<String>, FrameError> {
        let Some(header_len) = self
            .buffer
            .windows(HEADER_END.len())
            .position(|window| window == HEADER_END)
        else {
            return Ok(None);
        };
        let header = self
            .buffer
            .get(..header_len)
            .ok_or(FrameError::MissingLength)?;
        let length = body_length(header)?;
        let start = header_len.saturating_add(HEADER_END.len());
        let end = start.saturating_add(length);

        let Some(body) = self.buffer.get(start..end) else {
            return Ok(None);
        };
        let text = String::from_utf8(body.to_vec())
            .ok()
            .ok_or(FrameError::NotUtf8)?;
        self.buffer.drain(..end);

        Ok(Some(text))
    }
}

fn body_length(header: &[u8]) -> Result<usize, FrameError> {
    let text = std::str::from_utf8(header)
        .ok()
        .ok_or(FrameError::MissingLength)?;
    let value = text
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case(LENGTH_HEADER))
        .map(|(_, value)| value.trim())
        .ok_or(FrameError::MissingLength)?;
    let length: usize = value.parse().ok().ok_or(FrameError::MissingLength)?;

    if length > MAX_BODY {
        return Err(FrameError::TooLong(length));
    }

    Ok(length)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[test]
    fn encodes_the_byte_length_not_the_char_count() {
        assert_eq!(encode("é"), b"Content-Length: 2\r\n\r\n\xc3\xa9".to_vec());
    }

    #[test]
    fn splits_two_frames_in_one_chunk() {
        let mut decoder = Decoder::new();
        let mut bytes = encode("{\"a\":1}");
        bytes.extend(encode("{\"b\":2}"));

        assert_eq!(
            decoder.push(&bytes).unwrap(),
            vec!["{\"a\":1}", "{\"b\":2}"]
        );
    }

    #[test]
    fn holds_a_partial_frame_until_the_rest_arrives() {
        let mut decoder = Decoder::new();
        let bytes = encode("{\"a\":1}");
        let (head, tail) = bytes.split_at(bytes.len() - 3);

        assert_eq!(decoder.push(head).unwrap(), Vec::<String>::new());
        assert_eq!(decoder.push(tail).unwrap(), vec!["{\"a\":1}"]);
    }

    #[test]
    fn reads_the_header_name_without_case_and_ignores_other_headers() {
        let mut decoder = Decoder::new();
        let wire = b"Content-Type: x\r\ncontent-length: 2\r\n\r\n{}";

        assert_eq!(decoder.push(wire).unwrap(), vec!["{}"]);
    }

    #[rstest]
    #[case(b"X: 1\r\n\r\n{}".as_slice(), FrameError::MissingLength)]
    #[case(b"Content-Length: nope\r\n\r\n".as_slice(), FrameError::MissingLength)]
    #[case(b"Content-Length: 99999999999\r\n\r\n".as_slice(), FrameError::TooLong(99_999_999_999))]
    #[case(b"Content-Length: 1\r\n\r\n\xff".as_slice(), FrameError::NotUtf8)]
    fn refuses_a_broken_frame(#[case] wire: &[u8], #[case] expected: FrameError) {
        assert_eq!(Decoder::new().push(wire).unwrap_err(), expected);
    }
}
