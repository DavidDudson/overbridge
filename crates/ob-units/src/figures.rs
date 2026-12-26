use std::fmt;

use crate::{Count, Millis};

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Measure(f64);

impl From<f64> for Measure {
    fn from(raw: f64) -> Self {
        Self(raw)
    }
}

impl Measure {
    #[must_use]
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a float to integer cast saturates, and NaN becomes 0"
    )]
    pub fn nearest(self) -> Count {
        Count::from(self.0.round() as u64)
    }

    #[must_use]
    pub fn tenths(self) -> Count {
        Self(self.0 * 10.0).nearest()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortSpan(Millis);

impl From<Millis> for ShortSpan {
    fn from(span: Millis) -> Self {
        Self(span)
    }
}

impl fmt::Display for ShortSpan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ms = u64::from(self.0);
        if ms < 1000 {
            return write!(f, "{ms}ms");
        }
        if ms < 10_000 {
            let tenths = ms.saturating_add(50) / 100;
            return write!(f, "{}.{}s", tenths / 10, tenths % 10);
        }
        let seconds = ms.saturating_add(500) / 1000;
        if seconds < 60 {
            return write!(f, "{seconds}s");
        }
        let minutes = seconds / 60;
        if minutes < 60 {
            return write!(f, "{minutes}m{:02}s", seconds % 60);
        }

        write!(f, "{}h{:02}m", minutes / 60, minutes % 60)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortCount(Count);

impl From<Count> for ShortCount {
    fn from(count: Count) -> Self {
        Self(count)
    }
}

impl fmt::Display for ShortCount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = u64::from(self.0);
        let (unit, suffix) = if count >= 1_000_000 {
            (1_000_000, 'M')
        } else if count >= 10_000 {
            (1000, 'k')
        } else {
            return write!(f, "{count}");
        };
        let tenths = count
            .saturating_add(unit / 20)
            .checked_div(unit / 10)
            .unwrap_or_default();

        write!(f, "{}.{}{suffix}", tenths / 10, tenths % 10)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Share {
    part: Millis,
    whole: Millis,
}

impl Share {
    #[must_use]
    pub const fn of(part: Millis, whole: Millis) -> Self {
        Self { part, whole }
    }
}

impl fmt::Display for Share {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (part, whole) = (u64::from(self.part), u64::from(self.whole));
        let tenths = part
            .saturating_mul(1000)
            .saturating_add(whole / 2)
            .checked_div(whole)
            .unwrap_or_default();

        write!(f, "{}.{}%", tenths / 10, tenths % 10)
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(2.5, 3, 25)]
    #[case(70.04, 70, 700)]
    #[case(-1.0, 0, 0)]
    #[case(f64::NAN, 0, 0)]
    fn a_measure_rounds_to_a_whole_number(
        #[case] raw: f64,
        #[case] whole: u64,
        #[case] tenths: u64,
    ) {
        assert_eq!(Measure::from(raw).nearest(), Count::from(whole));
        assert_eq!(Measure::from(raw).tenths(), Count::from(tenths));
    }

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
        assert_eq!(ShortSpan::from(Millis::from(ms)).to_string(), text);
    }

    #[rstest]
    #[case(9_999, "9999")]
    #[case(10_000, "10.0k")]
    #[case(38_450, "38.5k")]
    #[case(38_400_000, "38.4M")]
    fn a_count_shortens_from_ten_thousand(#[case] count: u64, #[case] text: &str) {
        assert_eq!(ShortCount::from(Count::from(count)).to_string(), text);
    }

    #[rstest]
    #[case(70, 100, "70.0%")]
    #[case(1, 3, "33.3%")]
    #[case(5, 0, "0.0%")]
    fn a_share_of_nothing_is_zero(#[case] part: u64, #[case] whole: u64, #[case] text: &str) {
        let share = Share::of(Millis::from(part), Millis::from(whole));
        assert_eq!(share.to_string(), text);
    }
}
