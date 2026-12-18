//! The order of `String.prototype.localeCompare` for ASCII text, as the root collation gives it: punctuation, then digits,
//! then letters ignoring case; ties go lower case first. Characters past ASCII compare by code point after all of those.

use std::cmp::Ordering;

/// Punctuation in the root collation's order; a space sorts before all of it.
const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// The primary weight and the case weight of one character.
fn weight(ch: char) -> (u32, u8) {
    if ch.is_ascii_whitespace() {
        return (0, 0);
    }
    if let Some(pos) = PUNCTUATION.find(ch) {
        return (u32::try_from(pos).unwrap_or(0).saturating_add(1), 0);
    }
    if ch.is_ascii_digit() {
        return (
            100_u32.saturating_add(u32::from(ch).saturating_sub(u32::from('0'))),
            0,
        );
    }
    if ch.is_ascii_alphabetic() {
        let lower = ch.to_ascii_lowercase();

        return (
            200_u32.saturating_add(u32::from(lower).saturating_sub(u32::from('a'))),
            u8::from(ch.is_ascii_uppercase()),
        );
    }

    (1000_u32.saturating_add(u32::from(ch)), 0)
}

/// How `left.localeCompare(right)` orders two texts.
#[must_use]
pub(crate) fn compare(left: &str, right: &str) -> Ordering {
    let primary = |text: &str| text.chars().map(|ch| weight(ch).0).collect::<Vec<_>>();
    let case = |text: &str| text.chars().map(|ch| weight(ch).1).collect::<Vec<_>>();

    primary(left)
        .cmp(&primary(right))
        .then_with(|| case(left).cmp(&case(right)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::letters_ignore_case("b", "A", Ordering::Greater)]
    #[case::lower_before_upper("a", "A", Ordering::Less)]
    #[case::digits_before_letters("9", "a", Ordering::Less)]
    #[case::punctuation_before_digits("-", "0", Ordering::Less)]
    #[case::underscore_before_hyphen("_", "-", Ordering::Less)]
    #[case::prefix_first("log", "logs", Ordering::Less)]
    #[case::equal("a.b", "a.b", Ordering::Equal)]
    #[case::case_is_a_tie_break("Ab", "aC", Ordering::Less)]
    fn orders_like_locale_compare(#[case] left: &str, #[case] right: &str, #[case] want: Ordering) {
        assert_eq!(compare(left, right), want);
    }
}
