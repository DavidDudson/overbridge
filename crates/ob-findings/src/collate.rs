//! Name ordering equal to `String.prototype.localeCompare` over printable ASCII, for the keys and reviewer names the stats sort.

use std::cmp::Ordering;

/// ICU's order of the ASCII punctuation: all of it sorts before the digits, and the digits before the letters.
const PUNCTUATION: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

const DIGITS: u32 = 100;

const LETTERS: u32 = 200;

const OTHER: u32 = 1000;

fn rank(ch: char, first: char, base: u32) -> u32 {
    u32::from(ch)
        .saturating_sub(u32::from(first))
        .saturating_add(base)
}

fn primary(ch: char) -> u32 {
    if let Some(place) = PUNCTUATION.chars().position(|other| other == ch) {
        return u32::try_from(place).unwrap_or(0);
    }

    match ch {
        '0'..='9' => rank(ch, '0', DIGITS),
        'a'..='z' => rank(ch, 'a', LETTERS),
        'A'..='Z' => rank(ch, 'A', LETTERS),
        other => u32::from(other).saturating_add(OTHER),
    }
}

/// Orders `left` and `right` as `left.localeCompare(right)` does: the weight of every character first, then lower case before upper case.
pub(crate) fn locale_cmp(left: &str, right: &str) -> Ordering {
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
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn printable_ascii_sorts_as_javascript_sorts_it() {
        let printed = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789aAbBcCdDeEfFgGhHiIjJkKlLmMnNoOpPqQrRsStTuUvVwWxXyYzZ";
        let mut chars: Vec<String> = (32_u8..127)
            .map(|byte| char::from(byte).to_string())
            .collect();

        chars.sort_by(|left, right| locale_cmp(left, right));

        assert_eq!(chars.concat(), printed);
    }

    #[test]
    fn whole_names_sort_by_weight_then_case() {
        let mut names = vec![
            "panel/-",
            "coderabbit/x y",
            "a_b",
            "a-b",
            "Ab",
            "aB",
            "ab",
            "a b",
            "a/b",
        ];

        names.sort_by(|left, right| locale_cmp(left, right));

        assert_eq!(
            names,
            vec![
                "a b",
                "a_b",
                "a-b",
                "a/b",
                "ab",
                "aB",
                "Ab",
                "coderabbit/x y",
                "panel/-"
            ]
        );
    }
}
