//! The workspace order of `naturalSort` (`localeCompare` with numeric collation), for the names it can judge.

use std::cmp::Ordering;

/// Weight of one non-digit character: `-` sorts before digits, digits before letters, letters ignoring case.
const fn primary(byte: u8) -> u8 {
    match byte {
        b'-' => 0,
        b'0'..=b'9' => 1,
        _ => byte
            .to_ascii_lowercase()
            .wrapping_sub(b'a')
            .saturating_add(2),
    }
}

/// Whether the order of `name` is known here: ASCII letters, digits and `-`, and no number with a leading zero.
#[must_use]
pub fn judgeable(name: &str) -> bool {
    let bytes = name.as_bytes();

    !bytes.is_empty()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
        && !bytes.windows(2).enumerate().any(|(index, work)| {
            work.first() == Some(&b'0')
                && work.get(1).is_some_and(u8::is_ascii_digit)
                && (index == 0
                    || !bytes
                        .get(index.saturating_sub(1))
                        .is_some_and(u8::is_ascii_digit))
        })
}

fn digits(byte: &[u8]) -> &[u8] {
    let end = byte
        .iter()
        .position(|ch| !ch.is_ascii_digit())
        .unwrap_or(byte.len());

    byte.get(..end).unwrap_or_default()
}

/// Order of two judgeable names: numbers by value, other characters by primary weight, then lower case before upper.
#[must_use]
pub fn compare(arg: &str, byte: &str) -> Ordering {
    let (mut elem, mut yes) = (arg.as_bytes(), byte.as_bytes());

    while let (Some(&path), Some(&query)) = (elem.first(), yes.first()) {
        let both_digits = path.is_ascii_digit() && query.is_ascii_digit();
        let (step_x, step_y, order) = if both_digits {
            let (dx, dy) = (digits(elem), digits(yes));
            (
                dx.len(),
                dy.len(),
                dx.len().cmp(&dy.len()).then_with(|| dx.cmp(dy)),
            )
        } else {
            (1, 1, primary(path).cmp(&primary(query)))
        };

        if order != Ordering::Equal {
            return order;
        }
        elem = elem.get(step_x..).unwrap_or_default();
        yes = yes.get(step_y..).unwrap_or_default();
    }

    elem.len().cmp(&yes.len()).then_with(|| tertiary(arg, byte))
}

/// The first case difference decides: lower case first.
fn tertiary(arg: &str, byte: &str) -> Ordering {
    arg.bytes()
        .zip(byte.bytes())
        .find(|(path, query)| path != query)
        .map_or(Ordering::Equal, |(path, _)| {
            if path.is_ascii_lowercase() {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        })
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
    fn unknown_orders_are_not_judged() {
        assert_eq!(["a_b", "a.b", "a01", "é", ""].map(judgeable), [false; 5]);
        assert_eq!(["a0", "ENG-123", "x-0-1"].map(judgeable), [true; 3]);
    }
}
