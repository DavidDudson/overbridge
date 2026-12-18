//! `Number(text)` as JavaScript reads it: what the `--days` flag was parsed with.

use crate::js;

fn all_digits(text: &str) -> bool {
    text.chars().all(|ch| ch.is_ascii_digit())
}

/// A decimal literal: an optional sign, digits with an optional point (one side may be empty, not both), an optional exponent.
fn is_decimal(body: &str) -> bool {
    let unsigned = body.strip_prefix(['+', '-']).unwrap_or(body);
    let (mantissa, exponent) = unsigned
        .split_once(['e', 'E'])
        .map_or((unsigned, None), |(left, right)| (left, Some(right)));
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let exponent_ok = exponent.is_none_or(|digits| {
        let bare = digits.strip_prefix(['+', '-']).unwrap_or(digits);

        !bare.is_empty() && all_digits(bare)
    });

    all_digits(whole)
        && all_digits(fraction)
        && !(whole.is_empty() && fraction.is_empty())
        && exponent_ok
}

/// `0x`, `0o` and `0b` literals, which take no sign.
fn radix(body: &str) -> Option<f64> {
    let (digits, base) =
        [("0x", 16_u32), ("0o", 8), ("0b", 2)]
            .iter()
            .find_map(|(prefix, base)| {
                body.get(..2)
                    .filter(|head| head.eq_ignore_ascii_case(prefix))
                    .and_then(|_| body.get(2..))
                    .map(|rest| (rest, *base))
            })?;

    if digits.is_empty() {
        return Some(f64::NAN);
    }

    Some(
        digits
            .chars()
            .try_fold(0.0_f64, |sum, ch| {
                ch.to_digit(base)
                    .map(|digit| sum.mul_add(f64::from(base), f64::from(digit)))
            })
            .unwrap_or(f64::NAN),
    )
}

/// `Number(text)`.
pub(crate) fn to_number(text: &str) -> f64 {
    let body = js::trim(text);

    match body {
        "" => 0.0,
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ => radix(body).unwrap_or_else(|| {
            if is_decimal(body) {
                body.parse().unwrap_or(f64::NAN)
            } else {
                f64::NAN
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn text_reads_as_javascript_reads_it() {
        let table = [
            ("30", 30.0),
            (" 7 ", 7.0),
            ("", 0.0),
            ("1e1", 10.0),
            ("0x3C", 60.0),
            ("0b101", 5.0),
            ("0o17", 15.0),
            (".5", 0.5),
            ("5.", 5.0),
            ("-2", -2.0),
            ("+4", 4.0),
            ("Infinity", f64::INFINITY),
            ("-Infinity", f64::NEG_INFINITY),
        ];

        for (given, want) in table {
            assert_eq!(to_number(given).to_bits(), want.to_bits(), "{given:?}");
        }
    }

    #[test]
    fn text_that_is_no_number_is_nan() {
        for given in [
            "abc", "1.2.3", "1e", "e5", "0x", "0xg", "-0x10", ".", "+", "1 2", "inf", "nan",
        ] {
            assert!(to_number(given).is_nan(), "{given:?}");
        }
    }
}
