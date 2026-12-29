//! Bracketed paste for the panes: a pasted block is kept apart from typed bytes, however the reads cut it.

use crate::width::is_unsafe_code;

/// Asks the terminal to mark each paste, so it is never read as keys.
pub const PASTE_ON: &str = "\u{1b}[?2004h";
pub const PASTE_OFF: &str = "\u{1b}[?2004l";

const START: &[u8] = b"\x1b[200~";
const END: &[u8] = b"\x1b[201~";

/// One stretch of a read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chunk {
    /// Typed bytes, for the pane to decode.
    Keys(Vec<u8>),
    /// The text of one paste.
    Paste(String),
}

/// What a read left unfinished: an open paste, or the head of its start marker.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Paste {
    held: Vec<u8>,
    pasting: bool,
    muted: bool,
}

fn find(bytes: &[u8], marker: &[u8]) -> Option<usize> {
    bytes
        .windows(marker.len())
        .position(|window| window == marker)
}

/// How many trailing bytes may be the start of a paste marker the next read finishes.
fn split_marker(bytes: &[u8]) -> usize {
    (1..START.len())
        .find(|&length| {
            START
                .get(..length)
                .is_some_and(|head| bytes.ends_with(head))
        })
        .unwrap_or(0)
}

fn typed(bytes: &[u8]) -> Option<Chunk> {
    (!bytes.is_empty()).then(|| Chunk::Keys(bytes.to_vec()))
}

impl Paste {
    /// Splits one read.
    #[must_use]
    pub fn feed(&self, bytes: &[u8]) -> (Vec<Chunk>, Self) {
        // An escape the next read does not continue was the Escape key.
        let escaped = !self.pasting && self.held == b"\x1b" && !bytes.starts_with(b"[");
        let held: &[u8] = if escaped { &[] } else { &self.held };
        let data = [held, bytes].concat();
        let mut rest = data.as_slice();
        let mut pasting = self.pasting;
        let mut out: Vec<Chunk> = (escaped && !self.muted)
            .then(|| typed(&self.held))
            .flatten()
            .into_iter()
            .collect();

        loop {
            let marker = if pasting { END } else { START };
            let Some(at) = find(rest, marker) else { break };
            let (before, after) = rest.split_at(at);

            if pasting {
                out.push(Chunk::Paste(String::from_utf8_lossy(before).into_owned()));
            } else {
                out.extend(typed(before));
            }
            rest = after.get(marker.len()..).unwrap_or_default();
            pasting = !pasting;
        }

        let held = if pasting {
            rest
        } else {
            let (keys, cut) = rest.split_at(rest.len().saturating_sub(split_marker(rest)));

            out.extend(typed(keys));
            cut
        };

        (
            out,
            Self {
                held: held.to_vec(),
                pasting,
                muted: false,
            },
        )
    }

    /// Whether typed bytes are held back: call [`Paste::idle`] if no more input follows shortly.
    #[must_use]
    pub const fn holds_keys(&self) -> bool {
        !self.pasting && !self.held.is_empty()
    }

    /// Releases a held marker head as typed bytes. An open paste stays held.
    #[must_use]
    pub fn idle(self) -> (Vec<u8>, Self) {
        if self.pasting {
            return (Vec::new(), self);
        }

        let typed = if self.muted { Vec::new() } else { self.held };

        (typed, Self::default())
    }

    /// For input read while a job ran: a held head still completes a paste marker, but never becomes keys.
    #[must_use]
    pub fn mute(self) -> Self {
        Self {
            muted: true,
            ..self
        }
    }
}

/// A note is one line, so a paste's line breaks and tabs become spaces.
#[must_use]
pub fn one_line(pasted: &str) -> String {
    pasted
        .replace("\r\n", "\n")
        .chars()
        .map(|letter| match letter {
            '\r' | '\n' | '\t' => ' ',
            other => other,
        })
        .filter(|&letter| !is_unsafe_code(letter))
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_muted_head_is_never_released_but_still_completes_a_marker() {
        let muted = || Paste::default().feed(b"\x1b").1.mute();

        assert_eq!(
            (
                muted().idle().0,
                muted().feed(b"q").0,
                muted().feed(b"[200~y\x1b[201~").0
            ),
            (
                Vec::new(),
                vec![Chunk::Keys(b"q".to_vec())],
                vec![Chunk::Paste("y".to_owned())]
            )
        );
    }
}
