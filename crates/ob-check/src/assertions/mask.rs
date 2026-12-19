//! Source with string, template and comment contents blanked (length and newlines kept), so scans see code only.
//!
//! The scan runs over bytes: every blanked range starts and ends at an ASCII delimiter, so the result stays valid UTF-8 with the
//! same byte length.

/// One position on.
const fn inc(at: usize) -> usize {
    at.saturating_add(1)
}

/// A `/` starts a regex literal, not a division, after an operator or an opening bracket.
fn regex_allowed(src: &[u8], at: usize) -> bool {
    let before = src
        .get(..at)
        .unwrap_or_default()
        .iter()
        .rev()
        .find(|byte| **byte != b' ' && **byte != b'\t');

    before.is_none_or(|byte| b"(,=:[!&|?{};\n".contains(byte))
}

/// The offset where the line comment starting at `at` ends.
fn line_comment_end(src: &[u8], at: usize) -> usize {
    src.get(at..)
        .unwrap_or_default()
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(src.len(), |found| at.saturating_add(found))
}

/// The offset just past the block comment starting at `at`.
fn block_comment_end(src: &[u8], at: usize) -> usize {
    let from = at.saturating_add(2);

    src.get(from..)
        .unwrap_or_default()
        .windows(2)
        .position(|pair| pair == b"*/")
        .map_or(src.len(), |found| {
            from.saturating_add(found).saturating_add(2)
        })
}

/// The offset of the `/` that closes the regex literal opened at `at` (or where the scan stopped).
fn regex_end(src: &[u8], at: usize) -> usize {
    let mut pos = inc(at);
    let mut class = false;

    while let Some(byte) = src.get(pos).copied() {
        if byte == b'\n' || (!class && byte == b'/') {
            break;
        }
        match byte {
            b'\\' => pos = inc(pos),
            b'[' => class = true,
            b']' => class = false,
            _ => {}
        }
        pos = inc(pos);
    }

    pos
}

/// The offset of the quote `quote` that closes the string opened at `at` (or where the scan stopped).
fn string_end(src: &[u8], at: usize, quote: u8) -> usize {
    let mut pos = inc(at);

    while let Some(byte) = src.get(pos).copied() {
        if byte == quote {
            break;
        }
        if byte == b'\\' {
            pos = inc(pos);
        } else if quote != b'`' && byte == b'\n' {
            break;
        }
        pos = inc(pos);
    }

    pos
}

fn blank(out: &mut [u8], from: usize, to: usize) {
    let end = to.min(out.len());

    out.iter_mut()
        .take(end)
        .skip(from)
        .filter(|byte| **byte != b'\n')
        .for_each(|byte| *byte = b' ');
}

/// Source with string, template and comment contents blanked.
#[must_use]
pub(super) fn mask(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = bytes.to_vec();
    let mut at = 0_usize;

    while let Some(cur) = bytes.get(at).copied() {
        let next = bytes.get(inc(at)).copied();
        at = match (cur, next) {
            (b'/', Some(b'/')) => {
                let end = line_comment_end(bytes, at);
                blank(&mut out, at, end);
                end
            }
            (b'/', Some(b'*')) => {
                let end = block_comment_end(bytes, at);
                blank(&mut out, at, end);
                end
            }
            (b'/', _) if regex_allowed(bytes, at) => {
                let end = regex_end(bytes, at);
                blank(&mut out, inc(at), end);
                inc(end)
            }
            (b'"' | b'\'' | b'`', _) => {
                let end = string_end(bytes, at, cur);
                blank(&mut out, inc(at), end);
                inc(end)
            }
            _ => inc(at),
        };
    }

    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::mask;

    #[rstest]
    #[case::string("a = \"xy\" + b", "a = \"  \" + b")]
    #[case::line_comment("a // note\nb", "a        \nb")]
    #[case::block_comment("a /* x\ny */ b", "a     \n     b")]
    #[case::template_keeps_newline("`a\nb`", "` \n `")]
    #[case::regex_after_paren("f(/a\"b/)", "f(/   /)")]
    #[case::division_is_code("a / b / c", "a / b / c")]
    #[case::escaped_quote("'a\\'b' c", "'    ' c")]
    #[case::unterminated_string_ends_at_newline("'ab\ncd", "'  \ncd")]
    fn blanks_what_is_not_code(#[case] src: &str, #[case] expected: &str) {
        assert_eq!(mask(src), expected);
    }
}
