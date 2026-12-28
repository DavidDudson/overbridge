//! The age and "time ago" text of a span: one rule, and a [`Scale`] for each way a view counts.

use jiff::SignedDuration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Round {
    Down,
    Nearest,
}

impl Round {
    const fn quotient(self, value: u128, unit: u128) -> u128 {
        let value = match self {
            Self::Down => value,
            Self::Nearest => value.saturating_add(unit / 2),
        };

        match value.checked_div(unit) {
            Some(count) => count,
            None => 0,
        }
    }
}

/// A unit written while the count of base units is under `below`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Tier {
    below: u128,
    size: u128,
    suffix: char,
}

const fn tier(below: u128, size: u128, suffix: char) -> Tier {
    Tier {
        below,
        size,
        suffix,
    }
}

/// How a span is counted: first in a base unit, then in the largest unit its tier names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scale {
    base_ms: u128,
    base: Round,
    step: Round,
    tiers: &'static [Tier],
    last: Tier,
}

/// `5m`, `3h`, `2d`, in whole units passed.
pub const MINUTES: Scale = Scale {
    base_ms: 60_000,
    base: Round::Down,
    step: Round::Down,
    tiers: &[tier(60, 1, 'm'), tier(1_440, 60, 'h')],
    last: tier(u128::MAX, 1_440, 'd'),
};

/// `5m`, `3h`, `2d`, each step to the nearest.
pub const NEAREST_MINUTES: Scale = Scale {
    base_ms: 60_000,
    base: Round::Nearest,
    step: Round::Nearest,
    tiers: &[tier(60, 1, 'm'), tier(1_440, 60, 'h')],
    last: tier(u128::MAX, 1_440, 'd'),
};

/// `5s`, `5m`, `3h`, `2d`, in whole units passed.
pub const SECONDS: Scale = Scale {
    base_ms: 1_000,
    base: Round::Down,
    step: Round::Down,
    tiers: &[
        tier(60, 1, 's'),
        tier(3_600, 60, 'm'),
        tier(86_400, 3_600, 'h'),
    ],
    last: tier(u128::MAX, 86_400, 'd'),
};

/// `5s`, `5m`, `30h`: the nearest second, then whole units up to hours.
pub const SECONDS_TO_HOURS: Scale = Scale {
    base_ms: 1_000,
    base: Round::Nearest,
    step: Round::Down,
    tiers: &[tier(60, 1, 's'), tier(3_600, 60, 'm')],
    last: tier(u128::MAX, 3_600, 'h'),
};

/// `89s`, `89m`, `30h`: a unit is kept until the next one reads at least 1.5.
pub const SHORT: Scale = Scale {
    base_ms: 1_000,
    base: Round::Nearest,
    step: Round::Nearest,
    tiers: &[tier(90, 1, 's'), tier(5_400, 60, 'm')],
    last: tier(u128::MAX, 3_600, 'h'),
};

/// [`SHORT`] with days from two of them.
pub const SHORT_DAYS: Scale = Scale {
    base_ms: 1_000,
    base: Round::Nearest,
    step: Round::Nearest,
    tiers: &[
        tier(90, 1, 's'),
        tier(5_400, 60, 'm'),
        tier(172_800, 3_600, 'h'),
    ],
    last: tier(u128::MAX, 86_400, 'd'),
};

impl Scale {
    /// The text of `span`; a negative span reads as none.
    #[must_use]
    pub fn text(self, span: SignedDuration) -> String {
        let ms = u128::try_from(span.as_millis()).unwrap_or(0);
        let count = self.base.quotient(ms, self.base_ms);
        let Tier { size, suffix, .. } = self
            .tiers
            .iter()
            .copied()
            .find(|tier| count < tier.below)
            .unwrap_or(self.last);

        format!("{}{suffix}", self.step.quotient(count, size))
    }

    /// [`Scale::text`] of a count of milliseconds.
    #[must_use]
    pub fn ms(self, ms: i64) -> String {
        self.text(SignedDuration::from_millis(ms))
    }

    /// [`Scale::text`] of an unsigned count of milliseconds.
    #[must_use]
    pub fn unsigned_ms(self, ms: u64) -> String {
        self.ms(i64::try_from(ms).unwrap_or(i64::MAX))
    }

    /// [`Scale::text`] of fractional milliseconds; none for a span that is not a number.
    #[must_use]
    pub fn fractional_ms(self, ms: f64) -> String {
        self.text(SignedDuration::try_from_secs_f64(ms / 1_000.0).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case::minutes_floor(MINUTES, 3_599_999, "59m")]
    #[case::minutes_hours(MINUTES, 3_600_000, "1h")]
    #[case::minutes_days(MINUTES, 86_400_000, "1d")]
    #[case::minutes_future(MINUTES, -1, "0m")]
    #[case::nearest_up(NEAREST_MINUTES, 30_000, "1m")]
    #[case::nearest_hour(NEAREST_MINUTES, 5_400_000, "2h")]
    #[case::seconds(SECONDS, 59_999, "59s")]
    #[case::seconds_minutes(SECONDS, 60_000, "1m")]
    #[case::seconds_days(SECONDS, 172_800_000, "2d")]
    #[case::to_hours_rounds_seconds(SECONDS_TO_HOURS, 59_500, "1m")]
    #[case::to_hours_has_no_days(SECONDS_TO_HOURS, 172_800_000, "48h")]
    #[case::short_seconds(SHORT, 89_499, "89s")]
    #[case::short_minutes(SHORT, 89_500, "2m")]
    #[case::short_hours(SHORT, 5_400_000, "2h")]
    #[case::short_has_no_days(SHORT, 172_800_000, "48h")]
    #[case::short_days_hours(SHORT_DAYS, 172_799_000, "48h")]
    #[case::short_days(SHORT_DAYS, 172_800_000, "2d")]
    fn reads_a_span(#[case] scale: Scale, #[case] ms: i64, #[case] text: &str) {
        assert_eq!(scale.ms(ms), text);
    }

    #[rstest]
    #[case(f64::NAN, "0m")]
    #[case(-5_000.0, "0m")]
    #[case(120_000.5, "2m")]
    fn reads_fractional_milliseconds(#[case] ms: f64, #[case] text: &str) {
        assert_eq!(MINUTES.fractional_ms(ms), text);
    }
}
