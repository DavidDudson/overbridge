//! JavaScript's `String.prototype.trim`, which the TypeScript step used on the comment text.

/// `text` without the white space JavaScript trims: Unicode white space and the byte order mark, but not U+0085.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

const fn is_js_space(ch: char) -> bool {
    ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}')
}
