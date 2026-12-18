//! JavaScript's `String.prototype.trim`, which the TypeScript step used on the comment text.

/// `text` without the white space JavaScript trims: Unicode white space and the byte order mark, but not U+0085.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

const fn is_js_space(ch: char) -> bool {
    ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}')
}

#[cfg(test)]
mod tests {
    use super::js_trim;
    use pretty_assertions::assert_eq;

    #[test]
    fn it_trims_what_javascript_trims() {
        let table = [
            ("  padded  ", "padded"),
            ("\u{a0}x\u{feff}", "x"),
            (" \u{2028} ", ""),
            ("\u{85}x\u{85}", "\u{85}x\u{85}"),
            ("\t\r\nx", "x"),
        ];

        for (input, want) in table {
            assert_eq!(js_trim(input), want, "{input:?}");
        }
    }
}
