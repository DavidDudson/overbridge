//! SSE framing: bytes in, `event`/`id`/`data` frames out, whatever way the stream was cut into chunks.

/// An unended frame past this is dropped.
const MAX_PENDING: usize = 64 * 1024;

/// Added by `push` when a frame past `MAX_PENDING` was dropped: changes may have been lost.
pub const OVERFLOW: &str = "overflow";

/// A comment-only frame (the heartbeat) is not one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub event: String,
    /// The `id` when it is a sequence number.
    pub id: Option<u64>,
    pub data: String,
}

#[derive(Debug, Default)]
pub struct Frames {
    pending: Vec<u8>,
}

impl Frames {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: &[u8]) -> Vec<Frame> {
        self.pending
            .extend(chunk.iter().copied().filter(|byte| *byte != b'\r'));
        let mut frames = Vec::new();
        while let Some(end) = self.pending.windows(2).position(|pair| pair == b"\n\n") {
            let rest = self.pending.split_off(end.saturating_add(2));
            let text = std::mem::replace(&mut self.pending, rest);
            frames.extend(parse(&text));
        }
        if self.pending.len() > MAX_PENDING {
            self.pending.clear();
            frames.push(Frame {
                event: OVERFLOW.to_owned(),
                id: None,
                data: String::new(),
            });
        }

        frames
    }
}

fn parse(bytes: &[u8]) -> Option<Frame> {
    let text = String::from_utf8_lossy(bytes);
    let mut event = None;
    let mut id = None;
    let mut data = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("event:") {
            event = Some(name.trim().to_owned());
        } else if let Some(value) = line.strip_prefix("id:") {
            id = value.trim().parse().ok();
        } else if let Some(body) = line.strip_prefix("data:") {
            data.push(body.strip_prefix(' ').unwrap_or(body).to_owned());
        }
    }

    Some(Frame {
        event: event?,
        id,
        data: data.join("\n"),
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn frame(event: &str, id: Option<u64>, data: &str) -> Frame {
        Frame {
            event: event.to_owned(),
            id,
            data: data.to_owned(),
        }
    }

    #[test]
    fn heartbeats_are_skipped_and_ids_read() {
        let mut frames = Frames::new();
        let stream = ": connected\n\nevent: changed\nid: 7\ndata: {\"key\":\"a\"}\n\n: ping\n\nevent: resync\ndata: {}\n\n";

        assert_eq!(
            frames.push(stream.as_bytes()),
            [
                frame("changed", Some(7), "{\"key\":\"a\"}"),
                frame("resync", None, "{}")
            ]
        );
    }

    #[test]
    fn a_frame_cut_anywhere_is_read_when_it_ends() {
        let whole = b"event: changed\r\nid: 7\r\ndata: {\"key\":\"a\"}\r\n\r\n";
        for cut in 1..whole.len() {
            let mut frames = Frames::new();
            let (head, tail) = whole.split_at(cut);

            assert_eq!(frames.push(head), [], "cut at {cut}");
            assert_eq!(
                frames.push(tail),
                [frame("changed", Some(7), "{\"key\":\"a\"}")],
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn an_endless_frame_is_dropped_and_the_next_one_still_reads() {
        let mut frames = Frames::new();

        assert_eq!(
            frames.push(&"x".repeat(MAX_PENDING + 1).into_bytes()),
            [frame(OVERFLOW, None, "")],
            "the drop is reported, so the feed can reload"
        );
        assert_eq!(
            frames.push(b"event: a\ndata: 1\n\n".as_slice()),
            [frame("a", None, "1")]
        );
    }
}
