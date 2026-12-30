//! Which chunks of a review the user has viewed, each named by what it changes, so a mark survives a rebase and lapses
//! when the changed lines do.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::chunk::{Chunk, ChunkKind};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Seen {
    pub repo: String,
    pub file: String,
    /// Of the added and removed lines; of the header for a file without hunks.
    pub hash: u64,
    /// Which of the file's chunks with this hash, in diff order.
    pub copy: usize,
}

/// The viewed chunks by review.
pub type Viewed = BTreeMap<String, BTreeSet<Seen>>;

/// FNV-1a: the value is stored, so it must not change between builds.
fn fnv<'a>(lines: impl Iterator<Item = &'a str>) -> u64 {
    lines
        .flat_map(|line| line.bytes().chain(*b"\n"))
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// `None` for a binary change, whose content the diff does not hold.
fn content(chunk: &Chunk) -> Option<u64> {
    match chunk.kind {
        ChunkKind::Hunk => Some(fnv(chunk
            .lines
            .iter()
            .map(String::as_str)
            .filter(|line| line.starts_with(['+', '-'])))),
        ChunkKind::File => (!chunk.header.split(", ").any(|part| part == "binary"))
            .then(|| fnv(std::iter::once(chunk.header.as_str()))),
    }
}

/// One per chunk, in order.
#[must_use]
pub fn seen_of(chunks: &[Chunk]) -> Vec<Option<Seen>> {
    let mut copies: BTreeMap<(&str, &str, u64), usize> = BTreeMap::new();
    chunks
        .iter()
        .map(|chunk| {
            let hash = content(chunk)?;
            let next = copies.entry((&chunk.repo, &chunk.file, hash)).or_default();
            let copy = *next;
            *next = copy.saturating_add(1);
            Some(Seen {
                repo: chunk.repo.clone(),
                file: chunk.file.clone(),
                hash,
                copy,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::chunk::chunks_of;

    fn seen(body: &str) -> Vec<Option<Seen>> {
        let text = format!("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n{body}");
        seen_of(&chunks_of("r", &parse_diff(&text).expect("parses")))
    }

    #[test]
    fn a_mark_survives_a_rebase_and_lapses_when_a_changed_line_does() {
        let viewed = seen("@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n");
        let rebased = seen("@@ -41,3 +44,3 @@\n uno\n-two\n+TWO\n tres\n");
        let edited = seen("@@ -1,3 +1,3 @@\n one\n-two\n+Two\n three\n");

        assert_eq!(rebased, viewed);
        assert_ne!(edited, viewed);
    }

    #[test]
    fn a_second_copy_of_a_change_is_not_viewed_with_the_first() {
        let twins = seen("@@ -1 +1 @@\n-a\n+b\n@@ -9 +9 @@\n-a\n+b\n");
        let copies: Vec<usize> = twins.iter().flatten().map(|found| found.copy).collect();

        assert_eq!(copies, [0, 1]);
    }

    #[test]
    fn a_binary_change_has_no_mark() {
        let text = "diff --git a/a.png b/a.png\nindex 1..2 100644\nBinary files a/a.png and b/a.png differ\n";

        assert_eq!(
            seen_of(&chunks_of("r", &parse_diff(text).expect("parses"))),
            [None]
        );
    }
}
