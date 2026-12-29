//! The text of a measured duration: `42s`, `3m05s`, `2h07m`.

use jiff::SignedDuration;

/// Whole seconds as `42s`, `3m05s` or `2h07m`.
#[must_use]
pub fn clock_secs(secs: u64) -> String {
    let mins = secs / 60;

    match (secs, mins) {
        (..60, _) => format!("{secs}s"),
        (_, ..60) => format!("{mins}m{:02}s", secs % 60),
        _ => format!("{}h{:02}m", mins / 60, mins % 60),
    }
}

/// [`clock_secs`] of a count of milliseconds, to the nearest second.
#[must_use]
pub fn clock(ms: u64) -> String {
    clock_secs(ms.saturating_add(500) / 1000)
}

/// [`clock`] of a fractional count of milliseconds; a negative one reads `0s`.
#[must_use]
pub fn clock_ms(ms: f64) -> String {
    let nearest = (ms.max(0.0) / 1000.0 + 0.5).floor();
    let secs = SignedDuration::try_from_secs_f64(nearest).map_or(0, |span| span.as_secs());

    clock_secs(u64::try_from(secs).unwrap_or(0))
}

/// [`clock_ms`] with the short spans kept apart: `120ms` under a second, `3.4s` under ten.
#[must_use]
pub fn brief(ms: f64) -> String {
    if ms < 1000.0 {
        format!("{:.0}ms", (ms + 0.5).floor())
    } else if ms < 10_000.0 {
        format!("{}s", tenths(ms / 1000.0))
    } else {
        clock_ms(ms)
    }
}

/// [`brief`] of a whole count of milliseconds.
#[must_use]
pub fn brief_millis(ms: u64) -> String {
    let span = SignedDuration::from_millis(i64::try_from(ms).unwrap_or(i64::MAX));

    brief(span.as_millis_f64())
}

/// One decimal as JavaScript's `toFixed(1)` writes it: an exact tie (`.25`, `.75`) rounds up, where `{:.1}` rounds it to
/// even.
fn tenths(value: f64) -> String {
    let tie = ((value * 4.0) % 2.0 - 1.0).abs() < f64::EPSILON;
    let value = if tie {
        (value * 10.0).ceil() / 10.0
    } else {
        value
    };

    format!("{value:.1}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(0, "0s")]
    #[case(499, "0s")]
    #[case(500, "1s")]
    #[case(59_499, "59s")]
    #[case(59_500, "1m00s")]
    #[case(3_600_000, "1h00m")]
    fn clocks_to_the_nearest_second(#[case] ms: u64, #[case] want: &str) {
        assert_eq!(clock(ms), want);
    }

    #[rstest]
    #[case(0, "0ms")]
    #[case(999, "999ms")]
    #[case(1000, "1.0s")]
    #[case(9_949, "9.9s")]
    #[case(10_000, "10s")]
    #[case(59_500, "1m00s")]
    #[case(3_660_000, "1h01m")]
    fn briefs_a_whole_count(#[case] ms: u64, #[case] want: &str) {
        assert_eq!(brief_millis(ms), want);
    }

    #[rstest]
    #[case(-5000.0, "0s")]
    #[case(185_000.4, "3m05s")]
    fn clocks_fractions(#[case] ms: f64, #[case] want: &str) {
        assert_eq!(clock_ms(ms), want);
    }

    #[rstest]
    #[case(120.5, "121ms")]
    #[case(1000.0, "1.0s")]
    #[case(1250.0, "1.3s")]
    #[case(1450.0, "1.4s")]
    #[case(1750.0, "1.8s")]
    #[case(10_000.0, "10s")]
    #[case(7_620_000.0, "2h07m")]
    fn brief_keeps_short_spans_apart(#[case] ms: f64, #[case] want: &str) {
        assert_eq!(brief(ms), want);
    }
}
