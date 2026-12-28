//! The pane's word split for the shared word-level marks.

use std::sync::LazyLock;

#[cfg(test)]
pub(crate) use ob_termtext::Seg;
pub(crate) use ob_termtext::{WordPair, paint_segs};
use regex::Regex;

static TOKEN: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\s+|[\p{L}\p{N}_]+|[^\s\p{L}\p{N}_]").ok());

fn tokens(text: &str) -> Vec<&str> {
    TOKEN.as_ref().map_or_else(Vec::new, |found| {
        found.find_iter(text).map(|hit| hit.as_str()).collect()
    })
}

/// The shared and changed words; none when the lines are too long or too unlike to read as an edit.
#[must_use]
pub(crate) fn word_segments(before: &str, after: &str) -> Option<WordPair> {
    ob_termtext::word_segments(&tokens(before), &tokens(after))
}
