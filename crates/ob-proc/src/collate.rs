//! Name ordering equal to `String.prototype.localeCompare` for the characters workspace names use.

use std::cmp::Ordering;

/// The rank of `ch` counted from `first`, offset by `base`.
fn rank_from(ch: char, first: char, base: u32) -> u32 {
    u32::from(ch)
        .saturating_sub(u32::from(first))
        .saturating_add(base)
}

/// ICU puts `_ - : .` before digits and digits before letters, and compares letters without regard to case first.
fn primary(ch: char) -> u32 {
    match ch {
        '_' => 1,
        '-' => 2,
        ':' => 3,
        '.' => 4,
        '0'..='9' => rank_from(ch, '0', 10),
        'a'..='z' => rank_from(ch, 'a', 100),
        'A'..='Z' => rank_from(ch, 'A', 100),
        other => u32::from(other).saturating_add(1000),
    }
}

/// Orders `a` and `b` as `a.localeCompare(b)` does for names of ASCII letters, digits and `_-:.`.
///
/// Letter and punctuation weight decides first, then lower case before upper case from the left. Other characters sort after those, by code point.
#[must_use]
pub fn locale_cmp(left: &str, right: &str) -> Ordering {
    left.chars()
        .map(primary)
        .cmp(right.chars().map(primary))
        .then_with(|| {
            left.chars()
                .map(char::is_uppercase)
                .cmp(right.chars().map(char::is_uppercase))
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
        got.sort_by(|left, right| locale_cmp(left, right));
        assert_eq!(got, want);
    }
}
