//! Exact conversions between whole numbers and `f64`, with no `as` cast: the TypeScript side keeps milliseconds and seconds
//! in doubles, so the queue files and keys hold the same values.

const MANTISSA_BITS: u32 = 52;
const EXPONENT_BIAS: u64 = 1023;
const TWO_POW_32: f64 = 4_294_967_296.0;

/// `ms` as an `f64`; exact below 2^53, which no millisecond timestamp or span reaches.
pub(crate) fn ms_f64(ms: i64) -> f64 {
    let fallback = if ms < 0 { i32::MIN } else { i32::MAX };
    let high = i32::try_from(ms >> 32).unwrap_or(fallback);
    let low = u32::try_from(ms & 0xFFFF_FFFF).unwrap_or(0);

    f64::from(high).mul_add(TWO_POW_32, f64::from(low))
}

/// `value` truncated toward zero: 0 for NaN and anything below 1, `u64::MAX` for anything too big.
pub(crate) fn whole_u64(value: f64) -> u64 {
    if value.is_nan() || value < 1.0 {
        return 0;
    }

    let bits = value.to_bits();
    let power = u32::try_from(((bits >> MANTISSA_BITS) & 0x7FF).saturating_sub(EXPONENT_BIAS))
        .unwrap_or(u32::MAX);
    let mantissa = (bits & ((1 << MANTISSA_BITS) - 1)) | (1 << MANTISSA_BITS);

    if power >= MANTISSA_BITS {
        let shift = power.saturating_sub(MANTISSA_BITS);

        mantissa
            .checked_shl(shift)
            .filter(|shifted| shifted >> shift == mantissa)
            .unwrap_or(u64::MAX)
    } else {
        mantissa >> MANTISSA_BITS.saturating_sub(power)
    }
}

/// `value` truncated toward zero, saturating at the ends of `i64`.
pub(crate) fn whole_i64(value: f64) -> i64 {
    if value < 0.0 {
        i64::try_from(whole_u64(-value)).map_or(i64::MIN, i64::saturating_neg)
    } else {
        i64::try_from(whole_u64(value)).unwrap_or(i64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::zero(0, 0.0)]
    #[case::small(1_500, 1_500.0)]
    #[case::negative(-1_500, -1_500.0)]
    #[case::epoch_ms(1_700_000_000_123, 1_700_000_000_123.0)]
    #[case::last_exact(9_007_199_254_740_991, 9_007_199_254_740_991.0)]
    #[case::negative_epoch(-1_700_000_000_123, -1_700_000_000_123.0)]
    fn ms_are_exact(#[case] ms: i64, #[case] want: f64) {
        assert_eq!(ms_f64(ms).to_bits(), want.to_bits());
    }

    #[rstest]
    #[case::nan(f64::NAN, 0)]
    #[case::negative(-5.0, 0)]
    #[case::below_one(0.99, 0)]
    #[case::one(1.0, 1)]
    #[case::truncates(41.99, 41)]
    #[case::seconds(3_723.4, 3_723)]
    #[case::two_pow_52(4_503_599_627_370_496.0, 4_503_599_627_370_496)]
    #[case::two_pow_53(9_007_199_254_740_992.0, 9_007_199_254_740_992)]
    #[case::big(1.0e18, 1_000_000_000_000_000_000)]
    #[case::two_pow_63(9.223_372_036_854_776e18, 9_223_372_036_854_775_808)]
    #[case::too_big(1.0e30, u64::MAX)]
    #[case::infinite(f64::INFINITY, u64::MAX)]
    fn truncates_to_u64(#[case] value: f64, #[case] want: u64) {
        assert_eq!(whole_u64(value), want);
    }

    #[rstest]
    #[case::negative(-42.7, -42)]
    #[case::positive(42.7, 42)]
    #[case::zero(-0.5, 0)]
    #[case::low(-1.0e30, i64::MIN)]
    #[case::high(1.0e30, i64::MAX)]
    fn truncates_to_i64(#[case] value: f64, #[case] want: i64) {
        assert_eq!(whole_i64(value), want);
    }
}
