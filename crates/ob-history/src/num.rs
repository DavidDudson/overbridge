//! Number output the way JavaScript prints it, so JSON and text match the TypeScript command.

use num_traits::ToPrimitive;
use serde::Serializer;

/// Serialises a whole number as an integer (`12`, not `12.0`), as `JSON.stringify` does.
///
/// # Errors
///
/// Returns the serializer's error when it fails to write the value.
pub fn js_number<Source: Serializer>(
    value: &f64,
    text: Source,
) -> Result<Source::Ok, Source::Error> {
    match whole_exact(*value) {
        Some(whole) => text.serialize_i64(whole),
        None => text.serialize_f64(*value),
    }
}

/// A JSON number the way `JSON.stringify` prints it: a whole number as an integer, else the shortest round trip.
/// NaN and infinities are `null`, as in JavaScript.
#[must_use]
pub fn num(elem: f64) -> serde_json::Value {
    whole_exact(elem).map_or_else(
        || {
            serde_json::Number::from_f64(elem)
                .map_or(serde_json::Value::Null, serde_json::Value::Number)
        },
        serde_json::Value::from,
    )
}

/// The integer a double holds when it is whole and below 2^53, where the conversion is exact.
fn whole_exact(elem: f64) -> Option<i64> {
    if elem.fract() == 0.0 && elem.abs() < 9e15 {
        elem.to_i64()
    } else {
        None
    }
}

/// A count or an epoch time as a double. Every value this crate converts is far below 2^53, so it is exact; one that is not rounds.
#[must_use]
pub fn to_f64<Int: ToPrimitive + Copy>(value: Int) -> f64 {
    value.to_f64().unwrap_or(f64::MAX)
}

/// A double cut toward zero as an integer, as `as` does, but named: NaN is 0 and an out-of-range value saturates.
#[must_use]
pub(crate) fn to_i64(elem: f64) -> i64 {
    elem.to_i64().unwrap_or(if elem > 0.0 {
        i64::MAX
    } else if elem < 0.0 {
        i64::MIN
    } else {
        0
    })
}

/// A double cut toward zero as an index or count: NaN and negatives are 0, a value too big saturates.
#[must_use]
pub(crate) fn to_usize(elem: f64) -> usize {
    elem.to_usize()
        .unwrap_or(if elem > 0.0 { usize::MAX } else { 0 })
}

/// The `ceil(fraction * len)`-th item (1-based, at least the first) of a sorted list, the percentile rank JavaScript computes with
/// the product rounded before the ceiling.
#[must_use]
pub(crate) fn rank_of(fraction: f64, len: usize) -> usize {
    to_usize((fraction * to_f64(len)).ceil().max(1.0)).saturating_sub(1)
}

/// `Math.round` for non-negative values: halves round up.
#[must_use]
pub fn round_js(elem: f64) -> f64 {
    (elem + 0.5).floor()
}

/// `x.toFixed(digits)` for a non-negative `x`: an exact tie rounds up, where Rust's `{:.n}` rounds it to even.
#[must_use]
pub fn to_fixed(elem: f64, digits: usize) -> String {
    let exact = format!("{elem:.80}");
    let Some((whole, frac)) = exact.split_once('.') else {
        return format!("{elem:.digits$}");
    };
    let (kept, rest) = frac.split_at(digits.min(frac.len()));
    let tie = rest.starts_with('5') && rest.chars().skip(1).all(|ch| ch == '0');

    match (tie, whole.parse::<u128>(), kept.parse::<u128>()) {
        (true, Ok(int), Ok(tail)) => {
            let scale = 10_u128.pow(u32::try_from(digits).unwrap_or(0));
            let scaled = int
                .saturating_mul(scale)
                .saturating_add(tail)
                .saturating_add(1);
            format!(
                "{}.{:0>width$}",
                scaled.checked_div(scale).unwrap_or_default(),
                scaled.checked_rem(scale).unwrap_or_default(),
                width = digits
            )
        }
        _ => format!("{elem:.digits$}"),
    }
}

/// The index of the last item of `items`, or 0 when there is none.
#[must_use]
pub(crate) const fn last_index<Item>(items: &[Item]) -> usize {
    items.len().saturating_sub(1)
}

/// `x.toFixed(1)` for a non-negative `x`.
#[must_use]
pub(crate) fn to_fixed1(elem: f64) -> String {
    to_fixed(elem, 1)
}

/// `String(x)` for a number: a whole number without a fraction. Exponent forms (below 1e-6, from 1e21) are not reproduced; counters and times never get there.
#[must_use]
pub fn js_str(elem: f64) -> String {
    if elem.is_nan() {
        "NaN".to_owned()
    } else if elem.fract() == 0.0 && elem.abs() < 1e21 {
        format!("{elem:.0}")
    } else {
        format!("{elem}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(1.25, "1.3")]
    #[case(1.35, "1.4")]
    #[case(1.45, "1.4")]
    #[case(0.05, "0.1")]
    #[case(12.0, "12.0")]
    #[case(2.5, "2.5")]
    fn to_fixed_matches_javascript(#[case] elem: f64, #[case] want: &str) {
        assert_eq!(to_fixed1(elem), want, "toFixed(1) of {elem}");
    }

    #[rstest]
    #[case(0.125, 2, "0.13")]
    #[case(1.005, 2, "1.00")]
    #[case(2.0, 2, "2.00")]
    #[case(0.0625, 3, "0.063")]
    #[case(0.085, 3, "0.085")]
    fn to_fixed_takes_any_digit_count(
        #[case] elem: f64,
        #[case] digits: usize,
        #[case] want: &str,
    ) {
        assert_eq!(to_fixed(elem, digits), want, "toFixed({digits}) of {elem}");
    }

    #[rstest]
    #[case(12.0, "12")]
    #[case(0.5, "0.5")]
    #[case(123_456.0, "123456")]
    fn js_str_prints_what_string_prints(#[case] elem: f64, #[case] want: &str) {
        assert_eq!(js_str(elem), want);
    }

    #[rstest]
    #[case(0.5, 1.0)]
    #[case(1.49, 1.0)]
    #[case(2.5, 3.0)]
    fn round_matches_javascript(#[case] elem: f64, #[case] want: f64) {
        assert!(
            (round_js(elem) - want).abs() < f64::EPSILON,
            "round of {elem}"
        );
    }
}
