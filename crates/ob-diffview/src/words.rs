//! Word-level emphasis inside one removed/added line pair.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};

use similar::{ChangeTag, DiffTag, TextDiff};

/// A longer line (bytes, either side) is marked changed whole: a word diff of a minified bundle would stall the frame.
pub const MAX_LINE_BYTES: usize = 2000;

/// How finely a changed line pair is compared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Highlight {
    /// Only the characters that differ.
    #[default]
    Characters,
    /// The words that differ, on lines coloured whole.
    Words,
}

impl Highlight {
    pub const ALL: [Self; 2] = [Self::Characters, Self::Words];
}

/// Below this share of common characters two replaced runs are marked whole, not letter by letter.
const SIMILAR: f32 = 0.5;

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

/// Like [`token_spans`], then narrowed to the differing characters inside each replaced run that is alike enough.
#[must_use]
pub fn char_spans(old: &str, new: &str) -> (Vec<Span>, Vec<Span>) {
    let (mut left, mut right): (Vec<Span>, Vec<Span>) = (Vec::new(), Vec::new());
    if old == new || old.len() > MAX_LINE_BYTES || new.len() > MAX_LINE_BYTES {
        return word_spans(old, new);
    }
    let (before, after) = (tokens(old), tokens(new));
    for op in TextDiff::from_slices(&before, &after).ops() {
        let gone = before.get(op.old_range()).unwrap_or_default().concat();
        let came = after.get(op.new_range()).unwrap_or_default().concat();
        if op.tag() == DiffTag::Equal {
            grow(&mut left, gone.len(), false);
            grow(&mut right, came.len(), false);
            continue;
        }
        grow_replaced((&mut left, &gone), (&mut right, &came));
    }
    (left, right)
}

/// One replaced run: letter by letter when its two sides are alike, else each side whole.
fn grow_replaced((left, gone): (&mut Vec<Span>, &str), (right, came): (&mut Vec<Span>, &str)) {
    let chars = TextDiff::from_chars(gone, came);
    // A re-indent marked letter by letter would be drawn at its old depth in a word diff.
    let indent = |run: &str| !run.is_empty() && run.chars().all(char::is_whitespace);
    if chars.ratio() < SIMILAR || (indent(gone) && indent(came)) {
        grow_changed(left, gone.len());
        grow_changed(right, came.len());
        return;
    }
    for change in chars.iter_all_changes() {
        let len = change.value().len();
        match change.tag() {
            ChangeTag::Equal => {
                grow(left, len, false);
                grow(right, len, false);
            }
            ChangeTag::Delete => grow(left, len, true),
            ChangeTag::Insert => grow(right, len, true),
        }
    }
}

/// A side an insertion or removal has nothing of takes no empty span.
fn grow_changed(spans: &mut Vec<Span>, len: usize) {
    if len > 0 {
        grow(spans, len, true);
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Same,
    Removed,
    Added,
}

/// A byte range of the text [`merge_spans`] returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    pub start: usize,
    pub end: usize,
    pub change: Change,
}

/// One copy of a line pair, as wdiff draws it: unchanged text once, then at each change the removed words and the
/// added ones. `left` and `right` are the pair's [`word_spans`] or [`char_spans`].
#[must_use]
pub fn merge_spans(old: &str, new: &str, left: &[Span], right: &[Span]) -> (String, Vec<Piece>) {
    let mut text = String::new();
    let mut pieces = Vec::new();
    let mut push = |part: Option<&str>, change| {
        let Some(part) = part.filter(|part| !part.is_empty()) else {
            return;
        };
        let start = text.len();
        text.push_str(part);
        pieces.push(Piece {
            start,
            end: text.len(),
            change,
        });
    };
    let mut removed = left.iter().peekable();
    let mut added = right.iter().peekable();
    // Bytes of the current unchanged span already written, per side.
    let (mut used_old, mut used_new) = (0_usize, 0_usize);
    let blank = |part: Option<&str>| part.is_some_and(|part| part.chars().all(char::is_whitespace));
    loop {
        let gone = removed.next_if(|span| span.changed);
        let came = added.next_if(|span| span.changed);
        let gone = gone.and_then(|span| old.get(span.start..span.end));
        let came = came.and_then(|span| new.get(span.start..span.end));
        // A re-indented line keeps its new whitespace alone, or it would be drawn twice as deep.
        if !(blank(gone) && blank(came)) {
            push(gone, Change::Removed);
        }
        push(came, Change::Added);
        let (Some(was), Some(now)) = (removed.peek(), added.peek()) else {
            break;
        };
        let from = now.start.saturating_add(used_new);
        let rest_old = was.end.saturating_sub(was.start).saturating_sub(used_old);
        let rest_new = now.end.saturating_sub(from);
        let len = rest_old.min(rest_new);
        push(new.get(from..from.saturating_add(len)), Change::Same);
        used_old = used_old.saturating_add(len);
        used_new = used_new.saturating_add(len);
        if len == rest_old {
            removed.next();
            used_old = 0;
        }
        if len == rest_new {
            added.next();
            used_new = 0;
        }
    }
    (text, pieces)
}

/// [`char_spans`] or [`word_spans`], as `highlight` asks.
#[must_use]
pub fn line_spans(old: &str, new: &str, highlight: Highlight) -> (Vec<Span>, Vec<Span>) {
    match highlight {
        Highlight::Characters => char_spans(old, new),
        Highlight::Words => word_spans(old, new),
    }
}

/// Keyed by a hash of both lines and the highlight, so an entry never describes other text after a refresh; empties itself at its cap
/// instead of evicting one by one.
#[derive(Debug)]
pub struct SpanCache {
    cap: usize,
    map: HashMap<u64, (Vec<Span>, Vec<Span>)>,
}

fn key_of(old: &str, new: &str, highlight: Highlight) -> u64 {
    let mut hasher = DefaultHasher::new();
    highlight.hash(&mut hasher);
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

    pub fn pair(&mut self, old: &str, new: &str, highlight: Highlight) -> &(Vec<Span>, Vec<Span>) {
        let key = key_of(old, new, highlight);
        if self.map.len() >= self.cap && !self.map.contains_key(&key) {
            self.map.clear();
        }
        self.map
            .entry(key)
            .or_insert_with(|| line_spans(old, new, highlight))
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
    fn marks_only_the_differing_characters() {
        type Case<'a> = (&'a str, &'a str, &'a [&'a str], &'a [&'a str]);
        let cases: [Case<'_>; 5] = [
            ("123", "124", &["3"], &["4"]),
            ("(foo)", "(foo, bar)", &[], &[", bar"]),
            ("let x = 2023;", "let x = 2024;", &["3"], &["4"]),
            ("a two b", "a three b", &["two"], &["three"]),
            ("é1", "é2", &["1"], &["2"]),
        ];
        let (old, new) = ("        x", "    x");
        let (left, right) = char_spans(old, new);
        assert_eq!(merge_spans(old, new, &left, &right).0, "    x", "a dedent");
        for (old, new, gone, came) in cases {
            let (left, right) = char_spans(old, new);
            let changed = |text, spans: &[Span]| -> Vec<String> {
                marked(text, spans)
                    .into_iter()
                    .filter(|(_, changed)| *changed)
                    .map(|(part, _)| part.to_owned())
                    .collect()
            };
            assert_eq!(changed(old, &left), gone, "{old} / {new}");
            assert_eq!(changed(new, &right), came, "{old} / {new}");
        }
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
    fn merges_a_pair_into_one_copy_of_the_text() {
        use Change::{Added, Removed, Same};

        type Case<'a> = (&'a str, &'a str, &'a [(&'a str, Change)]);
        let cases: [Case<'_>; 4] = [
            ("  x", "    x", &[("    ", Added), ("x", Same)]),
            (
                "let x = 1;",
                "let y = 1;",
                &[
                    ("let ", Same),
                    ("x", Removed),
                    ("y", Added),
                    (" = 1;", Same),
                ],
            ),
            (
                "a c d",
                "a b c e",
                &[
                    ("a ", Same),
                    ("b ", Added),
                    ("c ", Same),
                    ("d", Removed),
                    ("e", Added),
                ],
            ),
            ("", "new", &[("new", Added)]),
        ];
        for (old, new, expected) in cases {
            let (left, right) = word_spans(old, new);
            let (text, pieces) = merge_spans(old, new, &left, &right);
            let got: Vec<(&str, Change)> = pieces
                .iter()
                .map(|piece| {
                    let part = text.get(piece.start..piece.end).unwrap_or("");
                    (part, piece.change)
                })
                .collect();
            assert_eq!(got, expected, "{old} / {new}");
        }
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
        cache.pair("a b", "a c", Highlight::Words);
        cache.pair("a b", "a c", Highlight::Words);
        cache.pair("a", "b", Highlight::Words);
        assert_eq!(cache.len(), 2);
        assert_eq!(
            marked("a b", &cache.pair("a b", "a c", Highlight::Words).0),
            [("a ", false), ("b", true)]
        );
        assert_eq!(
            marked("a x", &cache.pair("a x", "a c", Highlight::Words).0),
            [("a ", false), ("x", true)]
        );
        assert_eq!(cache.len(), 1);
    }
}
