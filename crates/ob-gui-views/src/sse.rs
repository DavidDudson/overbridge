//! The server's `GET /events` stream as the views it names.
//!
//! The server writes `event: changed` frames, each with a `data:` line holding `{"key": "..."}`, separated by a blank line. The shell
//! feeds the bytes it reads to [`Frames`], which gives back the views to read again, whatever way the stream was cut into chunks.

use serde::Deserialize;

use crate::key::ViewKey;

/// What is held of a frame that has not ended; a stream that never ends one is dropped past this.
const MAX_PENDING: usize = 64 * 1024;

#[derive(Deserialize)]
struct Changed {
    key: String,
}

/// The bytes of the frame being read.
#[derive(Debug, Default)]
pub struct Frames {
    pending: Vec<u8>,
}

impl Frames {
    /// A reader with nothing pending.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next `chunk` of the stream and gives the views named by the frames it completed, in order. A frame that is not a
    /// `changed` one, or names a view this build does not know, gives nothing.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<ViewKey> {
        self.pending
            .extend(chunk.iter().copied().filter(|byte| *byte != b'\r'));
        let mut keys = Vec::new();
        while let Some(end) = self.pending.windows(2).position(|pair| pair == b"\n\n") {
            let rest = self.pending.split_off(end.saturating_add(2));
            let frame = std::mem::replace(&mut self.pending, rest);
            keys.extend(key_of(&frame));
        }
        if self.pending.len() > MAX_PENDING {
            self.pending.clear();
        }

        keys
    }
}

fn key_of(frame: &[u8]) -> Option<ViewKey> {
    let text = String::from_utf8_lossy(frame);
    let mut event = None;
    let mut data = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("event:") {
            event = Some(name.trim().to_owned());
        } else if let Some(body) = line.strip_prefix("data:") {
            data.push(body.strip_prefix(' ').unwrap_or(body).to_owned());
        }
    }
    if event.as_deref() != Some("changed") {
        return None;
    }
    let changed: Changed = serde_json::from_str(&data.join("\n")).ok()?;

    ViewKey::from_changed(&changed.key)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const HELLO: &str = "event: hello\ndata: {\"schemaVersion\":1}\n\n";

    #[test]
    fn changed_frames_name_their_views_and_others_are_skipped() {
        let mut frames = Frames::new();
        let stream = format!(
            "{HELLO}: keep-alive\n\nevent: changed\ndata: {{\"key\":\"top:w1\"}}\n\nevent: changed\ndata: {{\"key\":\"nope\"}}\n\nevent: changed\ndata: {{\"key\":\"worklist\"}}\n\n"
        );

        assert_eq!(
            frames.push(stream.as_bytes()),
            [ViewKey::Top("w1".to_owned()), ViewKey::Worklist]
        );
    }

    #[test]
    fn a_frame_cut_anywhere_is_read_when_it_ends() {
        let whole = b"event: changed\r\ndata: {\"key\":\"top:w1\"}\r\n\r\n";
        for cut in 1..whole.len() {
            let mut frames = Frames::new();
            let (head, tail) = whole.split_at(cut);

            assert_eq!(frames.push(head), [], "cut at {cut}");
            assert_eq!(
                frames.push(tail),
                [ViewKey::Top("w1".to_owned())],
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn an_endless_frame_is_dropped_and_the_next_one_still_reads() {
        let mut frames = Frames::new();

        assert_eq!(frames.push(&"x".repeat(MAX_PENDING + 1).into_bytes()), []);
        assert_eq!(
            frames.push(b"event: changed\ndata: {\"key\":\"worklist\"}\n\n".as_slice()),
            [ViewKey::Worklist]
        );
    }
}
