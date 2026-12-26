use crate::Millis;

#[must_use]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float to integer cast saturates, and NaN becomes 0"
)]
pub const fn nearest(value: f64) -> u64 {
    value.round() as u64
}

#[must_use]
pub fn tenths(value: f64) -> u64 {
    nearest(value * 10.0)
}

#[must_use]
pub fn span_text(span: Millis) -> String {
    let ms = u64::from(span);
    if ms < 1000 {
        return format!("{ms}ms");
    }
    if ms < 10_000 {
        let tenths = ms.saturating_add(50) / 100;
        return format!("{}.{}s", tenths / 10, tenths % 10);
    }
    let seconds = ms.saturating_add(500) / 1000;
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m{:02}s", seconds % 60);
    }

    format!("{}h{:02}m", minutes / 60, minutes % 60)
}

#[must_use]
pub fn count_text(count: impl Into<u64>) -> String {
    let count = count.into();
    let scaled = |unit: u64| {
        let tenths = count
            .saturating_add(unit / 20)
            .checked_div(unit / 10)
            .unwrap_or_default();
        format!("{}.{}", tenths / 10, tenths % 10)
    };
    if count >= 1_000_000 {
        format!("{}M", scaled(1_000_000))
    } else if count >= 10_000 {
        format!("{}k", scaled(1000))
    } else {
        count.to_string()
    }
}

#[must_use]
pub fn share_text(part: Millis, whole: Millis) -> String {
    let (part, whole) = (u64::from(part), u64::from(whole));
    let tenths = part
        .saturating_mul(1000)
        .saturating_add(whole / 2)
        .checked_div(whole)
        .unwrap_or_default();

    format!("{}.{}%", tenths / 10, tenths % 10)
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(0, "0ms")]
    #[case(999, "999ms")]
    #[case(1000, "1.0s")]
    #[case(9_949, "9.9s")]
    #[case(10_000, "10s")]
    #[case(59_500, "1m00s")]
    #[case(125_000, "2m05s")]
    #[case(3_660_000, "1h01m")]
    fn a_span_reads_as_the_perf_pane_prints_it(#[case] ms: u64, #[case] text: &str) {
        assert_eq!(span_text(Millis::from(ms)), text);
    }

    #[rstest]
    #[case(9_999, "9999")]
    #[case(10_000, "10.0k")]
    #[case(38_450, "38.5k")]
    #[case(38_400_000, "38.4M")]
    fn a_count_shortens_from_ten_thousand(#[case] count: u64, #[case] text: &str) {
        assert_eq!(count_text(count), text);
    }

    #[rstest]
    #[case(70, 100, "70.0%")]
    #[case(1, 3, "33.3%")]
    #[case(5, 0, "0.0%")]
    fn a_share_of_nothing_is_zero(#[case] part: u64, #[case] whole: u64, #[case] text: &str) {
        assert_eq!(share_text(Millis::from(part), Millis::from(whole)), text);
    }
}
