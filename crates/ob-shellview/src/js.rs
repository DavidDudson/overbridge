//! JavaScript string and regex behaviour the ports depend on: its whitespace set, UTF-16 lengths and `replace` with a callback.

use regress::{Match, Regex};

/// ECMAScript `\s`, and what `String.prototype.trim` removes. Rust's `char::is_whitespace` differs (it has U+0085, lacks U+FEFF).
pub const fn is_ws(c: char) -> bool {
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

pub fn trim(s: &str) -> &str {
    s.trim_matches(is_ws)
}

pub fn trim_end(s: &str) -> &str {
    s.trim_end_matches(is_ws)
}

/// The non-empty pieces of `s.split(/\s+/)`.
pub fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(is_ws).filter(|w| !w.is_empty())
}

/// `s.length` in JavaScript: UTF-16 code units.
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.slice(0, n)` in code units. A cut through a surrogate pair leaves a lone surrogate in JS; here it becomes U+FFFD.
pub fn utf16_prefix(s: &str, n: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().take(n).collect();

    String::from_utf16_lossy(&units)
}

/// `s[from..to]`, or empty when the bounds are not on character boundaries.
pub fn sub(s: &str, from: usize, to: usize) -> &str {
    s.get(from..to).unwrap_or("")
}

pub fn from(s: &str, from: usize) -> &str {
    s.get(from..).unwrap_or("")
}

/// A pattern compiled once; every pattern in this crate is a literal, so a failure is a programming error caught by the first test.
#[expect(
    clippy::expect_used,
    reason = "pattern literals, proven valid by every test that touches them"
)]
pub fn re(pattern: &str, flags: &str) -> Regex {
    Regex::with_flags(pattern, flags).expect("pattern literal compiles")
}

pub fn is_match(re: &Regex, s: &str) -> bool {
    re.find(s).is_some()
}

/// Capture group `i` of `m` in `s`; `None` for a group that did not take part (JS `undefined`).
pub fn group<'a>(m: &Match, s: &'a str, i: usize) -> Option<&'a str> {
    m.group(i).and_then(|r| s.get(r))
}

/// `s.replace(re, f)` for a global `re` (or the first match of a non-global one).
pub fn replace_with(
    re: &Regex,
    s: &str,
    global: bool,
    mut f: impl FnMut(&Match) -> String,
) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last = 0;

    for m in re.find_iter(s) {
        out.push_str(sub(s, last, m.start()));
        out.push_str(&f(&m));
        last = m.end();

        if !global {
            break;
        }
    }

    out.push_str(from(s, last));
    out
}
