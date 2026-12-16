//! JavaScript string semantics the TypeScript original relied on.

/// `String.prototype.trim` whitespace: `WhiteSpace` and `LineTerminator`, which includes the BOM.
pub(crate) const fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

pub(crate) fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// Length of the leading whitespace, in characters.
pub(crate) fn indent_of(s: &str) -> usize {
    s.chars().take_while(|c| is_space(*c)).count()
}

pub(crate) fn strip_cr(s: &str) -> &str {
    s.strip_suffix('\r').unwrap_or(s)
}

/// `s.slice(1, -1)`: the text without its first and last character.
pub(crate) fn inner(s: &str) -> String {
    let mut chars = s.chars();
    chars.next();
    chars.next_back();

    chars.collect()
}

/// `Math.round` for a ratio: halves round toward positive infinity.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a percentage of two line counts is far inside i64"
)]
pub(crate) fn round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

/// An ordered map: iteration follows first insertion, as a JavaScript `Map` does.
#[derive(Debug, Clone)]
pub(crate) struct OrdMap<K, V> {
    entries: Vec<(K, V)>,
}

impl<K, V> Default for OrdMap<K, V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<K: PartialEq, V> OrdMap<K, V> {
    /// Apply `f` to the value at `key`, inserting `init()` first when there is none.
    pub(crate) fn update(&mut self, key: K, init: impl FnOnce() -> V, f: impl FnOnce(&mut V)) {
        if let Some((_, v)) = self.entries.iter_mut().find(|(k, _)| *k == key) {
            f(v);
        } else {
            let mut v = init();
            f(&mut v);
            self.entries.push((key, v));
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter().map(|(k, v)| (k, v))
    }

    pub(crate) const fn len(&self) -> usize {
        self.entries.len()
    }
}

impl<K: PartialEq> OrdMap<K, usize> {
    pub(crate) fn bump(&mut self, key: K) {
        self.update(key, || 0, |n| *n += 1);
    }
}
