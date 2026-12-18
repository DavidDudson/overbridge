//! The attach stream: `tag u8 | length u32 big endian | payload`, as `ob-pty` and `obd` write it.

use thiserror::Error;

/// Tag of a frame that carries terminal output; the first one is the replay.
pub const TAG_OUTPUT: u8 = 0;
/// Tag of the frame that ends the stream; its payload is the exit as JSON.
pub const TAG_EXIT: u8 = 1;
/// Largest payload a decoder accepts unless told otherwise.
pub const DEFAULT_MAX_PAYLOAD: usize = 16 * 1024 * 1024;

const HEADER_BYTES: usize = 5;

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
/// A frame with an unknown tag is skipped, so a newer daemon can add one without breaking an older GUI.
#[derive(Debug)]
pub struct FrameDecoder {
    pending: Vec<u8>,
    max_payload: usize,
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
        }
    }

    /// Adds bytes and returns every frame they complete.
    ///
    /// # Errors
    /// [`FrameError::TooLarge`] when a header announces more than the limit. The buffered bytes are dropped: the
    /// stream cannot be trusted past that point, so the caller reattaches.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, FrameError> {
        self.pending.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let mut consumed = 0_usize;
        while let Some((header, body)) = self
            .pending
            .get(consumed..)
            .and_then(|rest| rest.split_first_chunk::<HEADER_BYTES>())
        {
            let [tag, first, second, third, fourth] = *header;
            let length = usize::try_from(u32::from_be_bytes([first, second, third, fourth]))
                .unwrap_or(usize::MAX);
            if length > self.max_payload {
                self.pending.clear();
                return Err(FrameError::TooLarge {
                    length,
                    max: self.max_payload,
                });
            }
            let Some(payload) = body.get(..length) else {
                break;
            };
            match tag {
                TAG_OUTPUT => frames.push(Frame::Output(payload.to_vec())),
                TAG_EXIT => frames.push(Frame::Exit(payload.to_vec())),
                _ => {}
            }
            consumed = consumed.saturating_add(HEADER_BYTES).saturating_add(length);
        }
        self.pending.drain(..consumed);
        Ok(frames)
    }
}
