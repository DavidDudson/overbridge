//! JavaScript string semantics the TypeScript original relied on.

/// `String.prototype.trim` whitespace: `WhiteSpace` and `LineTerminator`, which includes the BOM.
pub(crate) const fn is_space(ch: char) -> bool {
    matches!(
        ch,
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

pub(crate) fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// Length of the leading whitespace, in characters.
pub(crate) fn indent_of(text: &str) -> usize {
    text.chars().take_while(|ch| is_space(*ch)).count()
}

pub(crate) fn strip_cr(text: &str) -> &str {
    text.strip_suffix('\r').unwrap_or(text)
}

/// `s.slice(1, -1)`: the text without its first and last character.
pub(crate) fn inner(text: &str) -> String {
    let mut chars = text.chars();
    chars.next();
    chars.next_back();

    chars.collect()
}

/// `Math.round` for a ratio: halves round toward positive infinity.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a percentage of two line counts is far inside i64"
)]
pub(crate) fn round(elem: f64) -> i64 {
    (elem + 0.5).floor() as i64
}

/// An ordered map: iteration follows first insertion, as a JavaScript `Map` does.
#[derive(Debug, Clone)]
pub(crate) struct OrdMap<Key, Val> {
    entries: Vec<(Key, Val)>,
}

impl<Key, Val> Default for OrdMap<Key, Val> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<Key: PartialEq, Val> OrdMap<Key, Val> {
    /// Apply `f` to the value at `key`, inserting `init()` first when there is none.
    pub(crate) fn update(
        &mut self,
        key: Key,
        init: impl FnOnce() -> Val,
        file: impl FnOnce(&mut Val),
    ) {
        if let Some((_, value)) = self.entries.iter_mut().find(|(kind, _)| *kind == key) {
            file(value);
        } else {
            let mut value = init();
            file(&mut value);
            self.entries.push((key, value));
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&Key, &Val)> {
        self.entries.iter().map(|(key, value)| (key, value))
    }

    pub(crate) const fn len(&self) -> usize {
        self.entries.len()
    }
}

impl<Key: PartialEq> OrdMap<Key, usize> {
    pub(crate) fn bump(&mut self, key: Key) {
        self.update(key, || 0, |name| *name += 1);
    }
}
