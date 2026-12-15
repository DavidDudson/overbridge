//! Number output the way JavaScript prints it, so JSON and text match the TypeScript command.

use serde::Serializer;

/// Serialises a whole number as an integer (`12`, not `12.0`), as `JSON.stringify` does.
pub fn js_number<S: Serializer>(value: &f64, s: S) -> Result<S::Ok, S::Error> {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "guarded: the value is whole and below 2^53, so the cast is exact"
    )]
    if value.fract() == 0.0 && value.abs() < 9e15 {
        s.serialize_i64(*value as i64)
    } else {
        s.serialize_f64(*value)
    }
}

/// A JSON number the way `JSON.stringify` prints it: a whole number as an integer, else the shortest round trip.
/// NaN and infinities are `null`, as in JavaScript.
#[must_use]
pub fn num(x: f64) -> serde_json::Value {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "guarded: the value is whole and below 2^53, so the cast is exact"
    )]
    if x.fract() == 0.0 && x.abs() < 9e15 {
        serde_json::Value::from(x as i64)
    } else {
        serde_json::Number::from_f64(x).map_or(serde_json::Value::Null, serde_json::Value::Number)
    }
}

/// `Math.round` for non-negative values: halves round up.
pub fn round_js(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `x.toFixed(1)` for a non-negative `x`: an exact tie rounds up, where Rust's `{:.1}` rounds it to even.
pub fn to_fixed1(x: f64) -> String {
    let exact = format!("{x:.60}");
    let Some((whole, frac)) = exact.split_once('.') else {
        return format!("{x:.1}");
    };
    let mut digits = frac.chars();
    let first = digits.next().and_then(|c| c.to_digit(10));
    let rest: String = digits.collect();
    let tie = rest.starts_with('5') && rest.chars().skip(1).all(|c| c == '0');

    match (tie, first, whole.parse::<u64>()) {
        (true, Some(tenth), Ok(int)) => {
            let tenths = int * 10 + u64::from(tenth) + 1;
            format!("{}.{}", tenths / 10, tenths % 10)
        }
        _ => format!("{x:.1}"),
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
    fn to_fixed_matches_javascript(#[case] x: f64, #[case] want: &str) {
        assert_eq!(to_fixed1(x), want, "toFixed(1) of {x}");
    }

    #[rstest]
    #[case(0.5, 1.0)]
    #[case(1.49, 1.0)]
    #[case(2.5, 3.0)]
    fn round_matches_javascript(#[case] x: f64, #[case] want: f64) {
        assert!((round_js(x) - want).abs() < f64::EPSILON, "round of {x}");
    }
}
