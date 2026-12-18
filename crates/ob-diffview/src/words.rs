//! Word-level emphasis inside one removed/added line pair.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};

use similar::{ChangeTag, TextDiff};

/// A line longer than this (bytes, either side) is marked changed as a whole: a word diff of a minified bundle
/// would stall the frame it is drawn in.
pub const MAX_LINE_BYTES: usize = 2000;

/// A byte range of a line and whether the word diff marked it changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub changed: bool,
}

fn grow(spans: &mut Vec<Span>, len: usize, changed: bool) {
    match spans.last_mut() {
        Some(last) if last.changed == changed => last.end = last.end.saturating_add(len),
        Some(last) => {
            let start = last.end;
            spans.push(Span {
                start,
                end: start.saturating_add(len),
                changed,
            });
        }
        None => spans.push(Span {
            start: 0,
            end: len,
            changed,
        }),
    }
}

/// The spans of `old` and of `new`, each covering its whole line in order. Equal lines give one unchanged span each.
#[must_use]
pub fn word_spans(old: &str, new: &str) -> (Vec<Span>, Vec<Span>) {
    let (mut left, mut right): (Vec<Span>, Vec<Span>) = (Vec::new(), Vec::new());
    if old == new {
        grow(&mut left, old.len(), false);
        grow(&mut right, new.len(), false);
    } else if old.len() > MAX_LINE_BYTES || new.len() > MAX_LINE_BYTES {
        grow(&mut left, old.len(), true);
        grow(&mut right, new.len(), true);
    } else {
        for change in TextDiff::from_words(old, new).iter_all_changes() {
            let len = change.value().len();
            match change.tag() {
                ChangeTag::Equal => {
                    grow(&mut left, len, false);
                    grow(&mut right, len, false);
                }
                ChangeTag::Delete => grow(&mut left, len, true),
                ChangeTag::Insert => grow(&mut right, len, true),
            }
        }
    }
    (left, right)
}

/// Spans per line pair, computed on first draw.
///
/// Keyed by a hash of both lines, so a cached entry can never describe other text after a refresh re-parses the
/// diff. It empties itself at its cap rather than evicting one by one.
#[derive(Debug)]
pub struct SpanCache {
    cap: usize,
    map: HashMap<u64, (Vec<Span>, Vec<Span>)>,
}

fn key_of(old: &str, new: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    old.hash(&mut hasher);
    new.hash(&mut hasher);
    hasher.finish()
}

impl SpanCache {
    #[must_use]
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            map: HashMap::new(),
        }
    }

    /// The spans of the pair `old`, `new`, computed the first time.
    pub fn pair(&mut self, old: &str, new: &str) -> &(Vec<Span>, Vec<Span>) {
        let key = key_of(old, new);
        if self.map.len() >= self.cap && !self.map.contains_key(&key) {
            self.map.clear();
        }
        self.map.entry(key).or_insert_with(|| word_spans(old, new))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn marked<'a>(text: &'a str, spans: &[Span]) -> Vec<(&'a str, bool)> {
        spans
            .iter()
            .map(|span| (text.get(span.start..span.end).unwrap_or(""), span.changed))
            .collect()
    }

    #[test]
    fn marks_changed_words_on_each_side() {
        let (left, right) = word_spans("let x = 1;", "let y = 1;");
        assert_eq!(
            marked("let x = 1;", &left),
            [("let ", false), ("x", true), (" = 1;", false)]
        );
        assert_eq!(
            marked("let y = 1;", &right),
            [("let ", false), ("y", true), (" = 1;", false)]
        );
    }

    #[test]
    fn equal_empty_and_long_lines() {
        let long = "w ".repeat(MAX_LINE_BYTES);
        let cases: [(&str, &str, bool); 3] = [
            ("same", "same", false),
            ("", "added", true),
            (&long, "short", true),
        ];
        for (old, new, changed) in cases {
            let (left, right) = word_spans(old, new);
            let whole = |spans: &[Span], text: &str| {
                spans
                    .iter()
                    .map(|span| span.end - span.start)
                    .sum::<usize>()
                    == text.len()
            };
            assert!(
                whole(&left, old) && whole(&right, new),
                "{old:.8} / {new:.8}"
            );
            assert_eq!(
                right.iter().any(|span| span.changed),
                changed,
                "{old:.8} / {new:.8}"
            );
        }
    }

    #[test]
    fn cache_keys_on_text_and_empties_when_full() {
        let mut cache = SpanCache::new(2);
        cache.pair("a b", "a c");
        cache.pair("a b", "a c");
        cache.pair("a", "b");
        assert_eq!(cache.len(), 2);
        // The same pair of lines gives the same spans; different text at the same place never reuses them.
        assert_eq!(
            marked("a b", &cache.pair("a b", "a c").0),
            [("a ", false), ("b", true)]
        );
        assert_eq!(
            marked("a x", &cache.pair("a x", "a c").0),
            [("a ", false), ("x", true)]
        );
        assert_eq!(cache.len(), 1);
    }
}
