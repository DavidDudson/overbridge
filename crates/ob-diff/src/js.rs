//! JavaScript string semantics the TypeScript original relied on.

use indexmap::IndexMap;
use std::hash::Hash;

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

/// An ordered map: iteration follows first insertion, as a JavaScript `Map` does.
pub(crate) type OrdMap<Key, Val> = IndexMap<Key, Val>;

/// Add one to the count at `key`, inserting 1 first when there is none.
pub(crate) fn bump<Key: Hash + Eq>(map: &mut OrdMap<Key, usize>, key: Key) {
    let count = map.entry(key).or_insert(0);
    *count = count.saturating_add(1);
}
