//! `String.prototype.localeCompare` for the plain ASCII names a panel sorts by (persona slugs and file paths), as the CLDR root collation orders them.
//! Letters compare without case first, then a lower-case letter sorts before its upper-case twin. A string with a character outside printable ASCII has no answer here.

use std::cmp::Ordering;

/// Punctuation in the order the collation puts it, ahead of digits and letters.
const PUNCTUATION: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

fn primary(found: char) -> Option<u32> {
    if let Some(at) = PUNCTUATION.chars().position(|known| known == found) {
        return u32::try_from(at).ok();
    }
    if let Some(digit) = found.to_digit(10) {
        return Some(digit.saturating_add(100));
    }

    found
        .is_ascii_alphabetic()
        .then(|| u32::from(found.to_ascii_lowercase()).saturating_sub(u32::from('a')))
        .map(|rank| rank.saturating_add(200))
}

fn keys(text: &str) -> Option<Vec<u32>> {
    text.chars().map(primary).collect()
}

/// Whether `text` can be compared here.
pub(super) fn known(text: &str) -> bool {
    keys(text).is_some()
}

fn case_keys(text: &str) -> Vec<u32> {
    text.chars()
        .map(|found| u32::from(found.is_ascii_uppercase()))
        .collect()
}

/// `left.localeCompare(right)`; equal for a string `known` rejects.
pub(super) fn compare(left: &str, right: &str) -> Ordering {
    match (keys(left), keys(right)) {
        (Some(one), Some(two)) => one
            .cmp(&two)
            .then_with(|| case_keys(left).cmp(&case_keys(right))),
        _ => Ordering::Equal,
    }
}
