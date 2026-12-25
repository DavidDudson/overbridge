//! Word-level emphasis inside one removed/added line pair.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};

use similar::{ChangeTag, TextDiff};

/// A longer line (bytes, either side) is marked changed whole: a word diff of a minified bundle would stall the frame.
pub const MAX_LINE_BYTES: usize = 2000;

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

/// Each side's spans cover its whole line in order; equal lines give one unchanged span each.
#[must_use]
pub fn word_spans(old: &str, new: &str) -> (Vec<Span>, Vec<Span>) {
    spans_of(old, new, || TextDiff::from_words(old, new))
}

#[must_use]
pub fn token_spans(old: &str, new: &str) -> (Vec<Span>, Vec<Span>) {
    let (before, after) = (tokens(old), tokens(new));
    spans_of(old, new, || TextDiff::from_slices(&before, &after))
}

fn tokens(text: &str) -> Vec<&str> {
    let kind = |ch: char| {
        if ch.is_alphanumeric() || ch == '_' {
            Some(true)
        } else if ch.is_whitespace() {
            Some(false)
        } else {
            None
        }
    };
    let mut out = Vec::new();
    let mut start = 0_usize;
    let mut chars = text.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        let next = chars.peek().map(|&(_, next)| kind(next));
        if kind(ch).is_none() || next != Some(kind(ch)) {
            let end = at.saturating_add(ch.len_utf8());
            out.extend(text.get(start..end));
            start = end;
        }
    }
    out
}

fn spans_of<'a, 'b>(
    old: &str,
    new: &str,
    diff: impl FnOnce() -> TextDiff<'a, 'b, str>,
) -> (Vec<Span>, Vec<Span>) {
    let (mut left, mut right): (Vec<Span>, Vec<Span>) = (Vec::new(), Vec::new());
    if old == new {
        grow(&mut left, old.len(), false);
        grow(&mut right, new.len(), false);
    } else if old.len() > MAX_LINE_BYTES || new.len() > MAX_LINE_BYTES {
        grow(&mut left, old.len(), true);
        grow(&mut right, new.len(), true);
    } else {
        for change in diff().iter_all_changes() {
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

/// Keyed by a hash of both lines, so an entry never describes other text after a refresh; empties itself at its cap
/// instead of evicting one by one.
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
    #[test]
    fn token_spans_split_punctuation_off_a_word() {
        let changed = |line: &str, spans: Vec<Span>| -> Vec<String> {
            spans
                .iter()
                .filter(|span| span.changed)
                .filter_map(|span| line.get(span.start..span.end))
                .map(str::to_owned)
                .collect()
        };
        let (old, new) = ("é foo(a)", "é foo(b)");
        let (left, right) = token_spans(old, new);

        assert_eq!(changed(old, left), ["a"]);
        assert_eq!(changed(new, right), ["b"]);
    }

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
