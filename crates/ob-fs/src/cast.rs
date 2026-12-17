//! Numeric conversions without `as`: the one place that knows which steps lose bits.

/// A `u64` as the nearest `f64`; counts above 2^53 lose low bits.
#[must_use]
pub fn f64_from_u64(value: u64) -> f64 {
    let high = u32::try_from(value >> 32).unwrap_or(u32::MAX);
    let low = u32::try_from(value & u64::from(u32::MAX)).unwrap_or(u32::MAX);
    f64::from(high).mul_add(4_294_967_296.0, f64::from(low))
}

/// A `usize` as the nearest `f64`.
#[must_use]
pub fn f64_from_usize(value: usize) -> f64 {
    f64_from_u64(u64::try_from(value).unwrap_or(u64::MAX))
}

/// An `i64` as the nearest `f64`.
#[must_use]
pub fn f64_from_i64(value: i64) -> f64 {
    let magnitude = f64_from_u64(value.unsigned_abs());
    if value < 0 { -magnitude } else { magnitude }
}

/// The whole part of `value` as an `i64`, saturating at the ends; NaN is 0.
#[must_use]
pub fn i64_from_f64(value: f64) -> i64 {
    if value.is_nan() {
        return 0;
    }
    format!("{:.0}", value.trunc())
        .parse()
        .unwrap_or(if value < 0.0 { i64::MIN } else { i64::MAX })
}

/// The whole part of `value` as a `u64`, saturating at 0 and `u64::MAX`; NaN is 0.
#[must_use]
pub fn u64_from_f64(value: f64) -> u64 {
    if value.is_nan() || value <= 0.0 {
        return 0;
    }
    format!("{:.0}", value.trunc()).parse().unwrap_or(u64::MAX)
}

/// The whole part of `value` as a `usize`, saturating; NaN is 0.
#[must_use]
pub fn usize_from_f64(value: f64) -> usize {
    usize::try_from(u64_from_f64(value)).unwrap_or(usize::MAX)
}

/// The whole part of `value` as a `u32`, saturating; NaN is 0.
#[must_use]
pub fn u32_from_f64(value: f64) -> u32 {
    u32::try_from(u64_from_f64(value)).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(0, 0.0)]
    #[case(4_294_967_296, 4_294_967_296.0)]
    #[case(9_007_199_254_740_992, 9_007_199_254_740_992.0)]
    fn u64_to_float(#[case] value: u64, #[case] want: f64) {
        assert!((f64_from_u64(value) - want).abs() < f64::EPSILON, "{value}");
    }

    #[rstest]
    #[case(-3.9, -3)]
    #[case(3.9, 3)]
    #[case(f64::NAN, 0)]
    #[case(1e30, i64::MAX)]
    #[case(-1e30, i64::MIN)]
    fn float_to_i64(#[case] value: f64, #[case] want: i64) {
        assert_eq!(i64_from_f64(value), want);
    }

    #[rstest]
    #[case(-1.0, 0)]
    #[case(7.9, 7)]
    #[case(1e30, u64::MAX)]
    #[case(1.5e19, 15_000_000_000_000_000_000)]
    fn float_to_u64(#[case] value: f64, #[case] want: u64) {
        assert_eq!(u64_from_f64(value), want);
    }

    #[test]
    fn negative_i64_to_float() {
        assert!((f64_from_i64(-5) + 5.0).abs() < f64::EPSILON, "-5");
    }
}
