//! The workspace order of `naturalSort` (`localeCompare` with numeric collation), for the names it can judge.

use std::cmp::Ordering;

/// Weight of one non-digit character: `_`, `-` and `.` sort before digits, digits before letters, letters ignoring case.
const fn primary(byte: u8) -> u8 {
    match byte {
        b'_' => 0,
        b'-' => 1,
        b'.' => 2,
        b'0'..=b'9' => 3,
        _ => byte
            .to_ascii_lowercase()
            .wrapping_sub(b'a')
            .saturating_add(4),
    }
}

/// Whether the order of `name` is known here: what a workspace name may hold (ASCII letters, digits, `-`, `_` and `.`).
#[must_use]
pub fn judgeable(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn digits(byte: &[u8]) -> &[u8] {
    let end = byte
        .iter()
        .position(|ch| !ch.is_ascii_digit())
        .unwrap_or(byte.len());

    byte.get(..end).unwrap_or_default()
}

/// How a case difference orders: the lower case letter first.
const fn lower_first(letter: u8) -> Ordering {
    if letter.is_ascii_lowercase() {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

/// The digits of a number without its leading zeros, which numeric collation ignores.
fn value(run: &[u8]) -> &[u8] {
    let start = run.iter().position(|ch| *ch != b'0').unwrap_or(run.len());

    run.get(start..).unwrap_or_default()
}

/// Order of two names.
///
/// Numbers go by value (leading zeros ignored), other characters by primary weight, then the first case difference
/// decides, lower case first. Two numbers of equal value tie, so a sort keeps their order.
#[must_use]
pub fn compare(arg: &str, byte: &str) -> Ordering {
    let (mut elem, mut yes) = (arg.as_bytes(), byte.as_bytes());
    let mut case = Ordering::Equal;

    while let (Some(&path), Some(&query)) = (elem.first(), yes.first()) {
        let both_digits = path.is_ascii_digit() && query.is_ascii_digit();
        let (step_x, step_y, order) = if both_digits {
            let (dx, dy) = (digits(elem), digits(yes));
            let (vx, vy) = (value(dx), value(dy));
            (
                dx.len(),
                dy.len(),
                vx.len().cmp(&vy.len()).then_with(|| vx.cmp(vy)),
            )
        } else {
            if case == Ordering::Equal && path != query && primary(path) == primary(query) {
                case = lower_first(path);
            }
            (1, 1, primary(path).cmp(&primary(query)))
        };

        if order != Ordering::Equal {
            return order;
        }
        elem = elem.get(step_x..).unwrap_or_default();
        yes = yes.get(step_y..).unwrap_or_default();
    }

    elem.len().cmp(&yes.len()).then(case)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn sorted(names: &[&str]) -> Vec<String> {
        let mut value: Vec<String> = names.iter().map(|text| (*text).to_owned()).collect();
        value.sort_by(|arg, byte| compare(arg, byte));
        value
    }

    #[test]
    fn numbers_sort_by_value_and_case_is_ignored_first() {
        assert_eq!(
            sorted(&["ws10", "ws2", "WS1", "alpha", "Beta"]),
            ["alpha", "Beta", "WS1", "ws2", "ws10"]
        );
    }

    #[test]
    fn lower_case_precedes_upper_only_on_a_tie() {
        assert_eq!(sorted(&["Ab", "ab", "aa"]), ["aa", "ab", "Ab"]);
    }

    #[test]
    fn a_dash_precedes_a_digit_and_a_prefix_precedes_its_extension() {
        assert_eq!(sorted(&["a1", "a-1", "a"]), ["a", "a-1", "a1"]);
    }

    #[test]
    fn punctuation_precedes_digits_and_leading_zeros_do_not_count() {
        assert_eq!(
            sorted(&["a1", "a.", "a-", "a_", "a", "a10", "a2", "ab"]),
            ["a", "a_", "a-", "a.", "a1", "a2", "a10", "ab"]
        );
        assert_eq!(
            [("a01", "a1"), ("a1", "a01"), ("a00", "a0")].map(|(arg, byte)| compare(arg, byte)),
            [Ordering::Equal; 3]
        );
        assert_eq!(sorted(&["a01b", "a1B", "a1b"]), ["a01b", "a1b", "a1B"]);
    }

    #[test]
    fn only_names_a_workspace_may_hold_are_judged() {
        assert_eq!(["a b", "é", ""].map(judgeable), [false; 3]);
        assert_eq!(
            ["a0", "ENG-123", "x-0-1", "a_b", "a.b", "a01"].map(judgeable),
            [true; 6]
        );
    }
}
