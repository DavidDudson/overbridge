use regress::{Match, Regex};

/// ECMAScript `\s` and `trim`: unlike `char::is_whitespace`, includes U+FEFF and not U+0085.
#[must_use]
pub const fn is_ws(ch: char) -> bool {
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

pub fn trim(text: &str) -> &str {
    text.trim_matches(is_ws)
}

pub fn trim_end(text: &str) -> &str {
    text.trim_end_matches(is_ws)
}

/// As `split(/\s+/)`, non-empty pieces.
pub fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_ws).filter(|word| !word.is_empty())
}

/// UTF-16 code units, as JS `length`.
#[must_use]
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// UTF-16 code units; a cut through a surrogate pair becomes U+FFFD.
#[must_use]
pub fn utf16_prefix(text: &str, count: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().take(count).collect();

    String::from_utf16_lossy(&units)
}

/// Empty when the bounds are not on character boundaries.
#[must_use]
pub fn sub(text: &str, from: usize, to: usize) -> &str {
    text.get(from..to).unwrap_or("")
}

#[must_use]
pub fn from(text: &str, from: usize) -> &str {
    text.get(from..).unwrap_or("")
}

/// # Panics
/// When `pattern` or `flags` do not compile; all are literals here.
#[expect(
    clippy::expect_used,
    reason = "pattern literals, proven valid by every test that touches them"
)]
#[must_use]
pub fn re(pattern: &str, flags: &str) -> Regex {
    Regex::with_flags(pattern, flags).expect("pattern literal compiles")
}

#[must_use]
pub fn is_match(re: &Regex, text: &str) -> bool {
    re.find(text).is_some()
}

/// None for a group that did not take part (JS `undefined`).
#[must_use]
pub fn group<'a>(found: &Match, text: &'a str, index: usize) -> Option<&'a str> {
    found.group(index).and_then(|range| text.get(range))
}

/// As `s.replace(re, f)`: all matches only for a global `re`.
pub fn replace_with(
    re: &Regex,
    text: &str,
    global: bool,
    mut func: impl FnMut(&Match) -> String,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;

    for found in re.find_iter(text) {
        out.push_str(sub(text, last, found.start()));
        out.push_str(&func(&found));
        last = found.end();

        if !global {
            break;
        }
    }

    out.push_str(from(text, last));
    out
}
