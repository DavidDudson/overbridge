use jiff::SignedDuration;

const HOUR: SignedDuration = SignedDuration::from_hours(1);
const DAY: SignedDuration = SignedDuration::from_hours(24);

fn millis(span: SignedDuration) -> f64 {
    span.as_secs_f64() * 1000.0
}

#[must_use]
pub fn hours_ms(hours: f64) -> f64 {
    hours * millis(HOUR)
}

#[must_use]
pub fn days_ms(days: f64) -> f64 {
    days * millis(DAY)
}

#[must_use]
pub fn hours_before(now_ms: f64, hours: f64) -> f64 {
    hours.mul_add(-millis(HOUR), now_ms)
}

#[must_use]
pub fn days_before(now_ms: f64, days: f64) -> f64 {
    days.mul_add(-millis(DAY), now_ms)
}

#[must_use]
pub fn days_between(from_ms: f64, to_ms: f64) -> f64 {
    (to_ms - from_ms) / millis(DAY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case::hours(hours_ms(1.5), 5_400_000.0)]
    #[case::days(days_ms(2.0), 172_800_000.0)]
    #[case::hours_back(hours_before(10_000_000.0, 1.0), 6_400_000.0)]
    #[case::days_back(days_before(200_000_000.0, 1.0), 113_600_000.0)]
    #[case::part_days(days_between(0.0, 129_600_000.0), 1.5)]
    fn measures_spans(#[case] got: f64, #[case] want: f64) {
        assert_eq!(got, want);
    }
}
