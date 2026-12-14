//! The workspace order of `naturalSort` (`localeCompare` with numeric collation), for the names it can judge.

use std::cmp::Ordering;

/// Weight of one non-digit character: `-` sorts before digits, digits before letters, letters ignoring case.
const fn primary(b: u8) -> u8 {
    match b {
        b'-' => 0,
        b'0'..=b'9' => 1,
        _ => 2 + b.to_ascii_lowercase().wrapping_sub(b'a'),
    }
}

/// Whether the order of `name` is known here: ASCII letters, digits and `-`, and no number with a leading zero.
pub fn judgeable(name: &str) -> bool {
    let bytes = name.as_bytes();

    !bytes.is_empty()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        && !bytes.windows(2).enumerate().any(|(i, w)| {
            w.first() == Some(&b'0')
                && w.get(1).is_some_and(u8::is_ascii_digit)
                && (i == 0 || !bytes.get(i - 1).is_some_and(u8::is_ascii_digit))
        })
}

fn digits(b: &[u8]) -> &[u8] {
    let end = b
        .iter()
        .position(|c| !c.is_ascii_digit())
        .unwrap_or(b.len());

    b.get(..end).unwrap_or_default()
}

/// Order of two judgeable names: numbers by value, other characters by primary weight, then lower case before upper.
pub fn compare(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());

    while let (Some(&p), Some(&q)) = (x.first(), y.first()) {
        let both_digits = p.is_ascii_digit() && q.is_ascii_digit();
        let (step_x, step_y, order) = if both_digits {
            let (dx, dy) = (digits(x), digits(y));
            (
                dx.len(),
                dy.len(),
                dx.len().cmp(&dy.len()).then_with(|| dx.cmp(dy)),
            )
        } else {
            (1, 1, primary(p).cmp(&primary(q)))
        };

        if order != Ordering::Equal {
            return order;
        }
        x = x.get(step_x..).unwrap_or_default();
        y = y.get(step_y..).unwrap_or_default();
    }

    x.len().cmp(&y.len()).then_with(|| tertiary(a, b))
}

/// The first case difference decides: lower case first.
fn tertiary(a: &str, b: &str) -> Ordering {
    a.bytes()
        .zip(b.bytes())
        .find(|(p, q)| p != q)
        .map_or(Ordering::Equal, |(p, _)| {
            if p.is_ascii_lowercase() {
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
        let mut v: Vec<String> = names.iter().map(|s| (*s).to_owned()).collect();
        v.sort_by(|a, b| compare(a, b));
        v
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
