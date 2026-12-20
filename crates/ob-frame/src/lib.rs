//! The attach stream of the PTY host: `tag u8 | length u32 big endian | payload`.
//!
//! The host writes it with [`encode`]; every client (the tmux pane, the GUI terminal) reads it with [`FrameDecoder`]. [`parse`] is the
//! one loop that finds whole frames in bytes, and the decoder is built on it.

use thiserror::Error;

/// Tag of a frame that carries terminal output; the first one is the replay.
pub const TAG_OUTPUT: u8 = 0;
/// Tag of the frame that ends the stream; its payload is the exit as JSON.
pub const TAG_EXIT: u8 = 1;
/// Largest payload a decoder accepts unless told otherwise.
pub const DEFAULT_MAX_PAYLOAD: usize = 16 * 1024 * 1024;

const HEADER_BYTES: usize = 5;

/// One frame as bytes: the tag, the length and the payload.
#[must_use]
pub fn encode(tag: u8, payload: &[u8]) -> Vec<u8> {
    let len = u32::try_from(payload.len()).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(payload.len().saturating_add(HEADER_BYTES));
    out.push(tag);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);

    out
}

/// A whole frame found in a buffer, of any tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Raw<'buf> {
    pub tag: u8,
    pub payload: &'buf [u8],
}

/// The announced payload length of the header at the front of `buf`; none while the header is cut.
fn announced(buf: &[u8]) -> Option<usize> {
    let [_, first, second, third, fourth] = *buf.split_first_chunk::<HEADER_BYTES>()?.0;

    Some(usize::try_from(u32::from_be_bytes([first, second, third, fourth])).unwrap_or(usize::MAX))
}

/// The whole frames at the front of `buf` and how many bytes they took; a cut frame stays unread.
#[must_use]
pub fn parse(buf: &[u8]) -> (Vec<Raw<'_>>, usize) {
    let mut frames = Vec::new();
    let mut rest = buf;
    while let Some(len) = announced(rest) {
        let Some(tag) = rest.first().copied() else {
            break;
        };
        let Some((payload, next)) = rest
            .get(HEADER_BYTES..)
            .and_then(|body| body.split_at_checked(len))
        else {
            break;
        };
        frames.push(Raw { tag, payload });
        rest = next;
    }

    (frames, buf.len().saturating_sub(rest.len()))
}

/// One decoded frame of an attach stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// Bytes the terminal printed.
    Output(Vec<u8>),
    /// The session ended; the payload is the exit info as JSON.
    Exit(Vec<u8>),
}

/// A frame the decoder refuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum FrameError {
    /// The header announced more payload than the decoder allows.
    #[error("frame of {length} bytes is over the {max} byte limit")]
    TooLarge {
        /// Announced payload length.
        length: usize,
        /// The limit in force.
        max: usize,
    },
}

/// Splits a byte stream into frames, whatever the chunking.
///
/// A frame with an unknown tag is skipped, so a newer daemon can add one without breaking an older client.
#[derive(Debug)]
pub struct FrameDecoder {
    pending: Vec<u8>,
    max_payload: usize,
    /// The announced length that ended the stream, once one did.
    refused: Option<usize>,
}

impl Default for FrameDecoder {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_PAYLOAD)
    }
}

impl FrameDecoder {
    /// A decoder that refuses payloads over `max_payload` bytes.
    #[must_use]
    pub const fn new(max_payload: usize) -> Self {
        Self {
            pending: Vec::new(),
            max_payload,
            refused: None,
        }
    }

    /// The bytes of a frame still cut, waiting for the rest.
    #[must_use]
    pub fn pending(&self) -> &[u8] {
        &self.pending
    }

    /// Adds bytes and returns every frame they complete.
    ///
    /// # Errors
    /// [`FrameError::TooLarge`] when a header announces more than the limit. The stream cannot be trusted past that
    /// point: frames that came before the header are returned by that call, and every later call fails the same way, so
    /// the caller reattaches.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, FrameError> {
        if let Some(length) = self.refused {
            return Err(FrameError::TooLarge {
                length,
                max: self.max_payload,
            });
        }
        self.pending.extend_from_slice(bytes);
        let (raws, used) = parse(&self.pending);
        let limit = self.max_payload;
        let cut = raws.iter().position(|raw| raw.payload.len() > limit);
        let (kept, oversize) = cut.map_or_else(
            || {
                let announced = self
                    .pending
                    .get(used..)
                    .and_then(announced)
                    .filter(|length| *length > limit);

                (raws.as_slice(), announced)
            },
            |at| {
                (
                    raws.get(..at).unwrap_or_default(),
                    raws.get(at).map(|raw| raw.payload.len()),
                )
            },
        );
        let frames: Vec<Frame> = kept
            .iter()
            .filter_map(|raw| match raw.tag {
                TAG_OUTPUT => Some(Frame::Output(raw.payload.to_vec())),
                TAG_EXIT => Some(Frame::Exit(raw.payload.to_vec())),
                _ => None,
            })
            .collect();
        if let Some(length) = oversize {
            self.pending.clear();
            self.refused = Some(length);
            if frames.is_empty() {
                return Err(FrameError::TooLarge { length, max: limit });
            }

            return Ok(frames);
        }
        self.pending.drain(..used);

        Ok(frames)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_frame_is_tag_length_payload() {
        assert_eq!(encode(TAG_OUTPUT, b"hi"), [0, 0, 0, 0, 2, b'h', b'i']);
        assert_eq!(encode(TAG_EXIT, b""), [1, 0, 0, 0, 0]);
    }

    #[test]
    fn parse_takes_whole_frames_of_any_tag_and_leaves_a_cut_one() {
        let mut wire = encode(0, b"a");
        wire.extend(encode(7, b"z"));
        wire.extend(&encode(0, b"cut")[..6]);

        let (frames, used) = parse(&wire);

        assert_eq!(
            frames,
            [
                Raw {
                    tag: 0,
                    payload: b"a"
                },
                Raw {
                    tag: 7,
                    payload: b"z"
                }
            ]
        );
        assert_eq!(&wire[used..], &encode(0, b"cut")[..6]);
    }

    #[test]
    fn the_decoder_reads_what_the_encoder_wrote_in_any_chunking() {
        let mut wire = encode(TAG_OUTPUT, b"hello");
        wire.extend(encode(9, b"future"));
        wire.extend(encode(TAG_EXIT, b"{}"));
        let mut decoder = FrameDecoder::default();
        let mut got = Vec::new();

        for byte in &wire {
            got.extend(decoder.push(&[*byte]).unwrap());
        }

        assert_eq!(
            got,
            [
                Frame::Output(b"hello".to_vec()),
                Frame::Exit(b"{}".to_vec())
            ]
        );
        assert_eq!(decoder.pending(), b"");
    }

    #[test]
    fn an_oversize_header_ends_the_stream_after_the_frames_before_it() {
        let mut decoder = FrameDecoder::new(4);
        let mut bytes = encode(TAG_OUTPUT, b"ok");
        bytes.extend([TAG_OUTPUT, 0, 0, 0, 8]);

        assert_eq!(
            decoder.push(&bytes),
            Ok(vec![Frame::Output(b"ok".to_vec())])
        );
        assert_eq!(
            decoder.push(&encode(TAG_OUTPUT, b"more")),
            Err(FrameError::TooLarge { length: 8, max: 4 }),
            "the payload of the refused frame is never read as a header"
        );
        assert_eq!(
            decoder.push(&[]),
            Err(FrameError::TooLarge { length: 8, max: 4 })
        );
    }

    #[test]
    fn a_lone_oversize_header_is_an_error_at_once() {
        let mut decoder = FrameDecoder::new(4);

        assert_eq!(
            decoder.push(&[0, 0, 0, 0, 8]),
            Err(FrameError::TooLarge { length: 8, max: 4 })
        );
    }
}
