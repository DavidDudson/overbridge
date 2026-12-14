//! Name ordering equal to `String.prototype.localeCompare` for the characters workspace names use.

use std::cmp::Ordering;

/// ICU puts `_ - : .` before digits and digits before letters, and compares letters without regard to case first.
fn primary(c: char) -> u32 {
    match c {
        '_' => 1,
        '-' => 2,
        ':' => 3,
        '.' => 4,
        '0'..='9' => 10 + u32::from(c) - u32::from('0'),
        'a'..='z' => 100 + u32::from(c) - u32::from('a'),
        'A'..='Z' => 100 + u32::from(c) - u32::from('A'),
        other => 1000 + u32::from(other),
    }
}

/// Orders `a` and `b` as `a.localeCompare(b)` does for names of ASCII letters, digits and `_-:.`: by letter and
/// punctuation weight first, then lower case before upper case from the left. Other characters sort after those, by code point.
#[must_use]
pub fn locale_cmp(a: &str, b: &str) -> Ordering {
    a.chars()
        .map(primary)
        .cmp(b.chars().map(primary))
        .then_with(|| {
            a.chars()
                .map(char::is_uppercase)
                .cmp(b.chars().map(char::is_uppercase))
        })
}

#[cfg(test)]
mod tests {
    use super::locale_cmp;

    #[test]
    fn orders_like_locale_compare() {
        // The expected order is what `bun -e` prints for `.sort((a, b) => a.localeCompare(b))` over these names.
        let want = ["a_b", "a-b", "a-B", "A-b", "a:b", "a.b", "a1", "ab", "B"];
        let mut got = ["B", "ab", "a1", "a.b", "a:b", "A-b", "a-B", "a-b", "a_b"];
        got.sort_by(|a, b| locale_cmp(a, b));
        assert_eq!(got, want);
    }
}
