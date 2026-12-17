//! The last `cap` bytes a session wrote, replayed to whoever attaches.

use std::collections::VecDeque;

/// A byte ring: pushing past the cap drops the oldest bytes.
#[derive(Debug, Clone)]
pub struct Scrollback {
    cap: usize,
    bytes: VecDeque<u8>,
    dropped: u64,
}

impl Scrollback {
    #[must_use]
    pub const fn new(cap: usize) -> Self {
        Self {
            cap,
            bytes: VecDeque::new(),
            dropped: 0,
        }
    }

    pub fn push(&mut self, data: &[u8]) {
        if self.cap == 0 {
            self.dropped = self
                .dropped
                .saturating_add(u64::try_from(data.len()).unwrap_or(u64::MAX));
            return;
        }
        let keep = data.len().min(self.cap);
        let skipped = data.len().saturating_sub(keep);
        let overflow = self
            .bytes
            .len()
            .saturating_add(keep)
            .saturating_sub(self.cap);
        self.bytes.drain(..overflow);
        self.dropped = self
            .dropped
            .saturating_add(u64::try_from(skipped.saturating_add(overflow)).unwrap_or(u64::MAX));
        self.bytes.extend(data.iter().skip(skipped));
    }

    /// What is held, oldest first.
    #[must_use]
    pub fn snapshot(&self) -> Vec<u8> {
        self.bytes.iter().copied().collect()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Bytes pushed out since the start.
    #[must_use]
    pub const fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::Scrollback;

    #[rstest]
    #[case::under_cap(8, &[b"abc".as_slice()], "abc", 0)]
    #[case::exact(3, &[b"abc".as_slice()], "abc", 0)]
    #[case::wraps(4, &[b"abc".as_slice(), b"def".as_slice()], "cdef", 2)]
    #[case::one_big_push(3, &[b"abcdefg".as_slice()], "efg", 4)]
    #[case::zero_cap(0, &[b"abc".as_slice()], "", 3)]
    #[case::many_small(2, &[b"a".as_slice(), b"b".as_slice(), b"c".as_slice()], "bc", 1)]
    fn keeps_the_tail(
        #[case] cap: usize,
        #[case] pushes: &[&[u8]],
        #[case] held: &str,
        #[case] dropped: u64,
    ) {
        let mut scrollback = Scrollback::new(cap);
        for push in pushes {
            scrollback.push(push);
        }
        assert_eq!(scrollback.snapshot(), held.as_bytes(), "held bytes");
        assert_eq!(scrollback.dropped(), dropped, "dropped count");
    }
}
