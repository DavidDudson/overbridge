//! Values bucketed by local time, for any figure graphed over a window.

use num_traits::ToPrimitive as _;

const MINUTE_MS: f64 = 60_000.0;
const HOUR_MS: f64 = 3_600_000.0;
const DAY_MS: f64 = 86_400_000.0;
const WEEK_MS: f64 = 604_800_000.0;
/// The epoch fell on a Thursday: a local week starts this long before it, on Monday.
const MONDAY_MS: f64 = -259_200_000.0;
/// Past this span a day each is too many to read.
const DAILY_SPAN_MS: f64 = 60.0 * DAY_MS;

/// The local UTC offset in minutes at an instant in milliseconds.
pub type Offset<'a> = dyn Fn(f64) -> f64 + 'a;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    FiveMinutes,
    Hour,
    Day,
    Week,
}

impl Size {
    /// The size that reads well over `span_ms`.
    #[must_use]
    pub fn over(span_ms: f64) -> Self {
        match span_ms {
            span if span <= HOUR_MS => Self::FiveMinutes,
            span if span <= DAY_MS => Self::Hour,
            span if span <= DAILY_SPAN_MS => Self::Day,
            _ => Self::Week,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::FiveMinutes => "5m",
            Self::Hour => "1h",
            Self::Day => "1d",
            Self::Week => "1w",
        }
    }

    const fn ms(self) -> f64 {
        match self {
            Self::FiveMinutes => 5.0 * MINUTE_MS,
            Self::Hour => HOUR_MS,
            Self::Day => DAY_MS,
            Self::Week => WEEK_MS,
        }
    }

    const fn anchor(self) -> f64 {
        match self {
            Self::FiveMinutes | Self::Hour | Self::Day => 0.0,
            Self::Week => MONDAY_MS,
        }
    }
}

/// One bucket; `mean` and `median` are none when it is empty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bucket {
    pub start_ms: f64,
    /// Its start on the local clock, as milliseconds since that clock's epoch.
    pub wall_ms: f64,
    pub mean: Option<f64>,
    pub median: Option<f64>,
    pub count: usize,
}

#[must_use]
pub fn mean(values: &[f64]) -> Option<f64> {
    let count = values.len().to_f64().filter(|count| *count > 0.0)?;

    Some(values.iter().sum::<f64>() / count)
}

fn median(sorted: &[f64]) -> Option<f64> {
    let upper = *sorted.get(sorted.len() / 2)?;
    let lower = *sorted.get(sorted.len().saturating_sub(1) / 2)?;

    Some(f64::midpoint(lower, upper))
}

/// The buckets from the one holding `from` to the one holding `to`, oldest first, over `(at, value)` points.
#[must_use]
pub fn buckets(
    points: &[(f64, f64)],
    (from, to): (f64, f64),
    size: Size,
    offset: &Offset<'_>,
) -> Vec<Bucket> {
    let local = |at: f64| offset(at).mul_add(MINUTE_MS, at);
    let index = |at: f64| ((local(at) - size.anchor()) / size.ms()).floor();
    let mut sorted: Vec<(f64, f64)> = points
        .iter()
        .filter(|(at, _)| *at >= from && *at <= to)
        .map(|(at, value)| (index(*at), *value))
        .collect();
    sorted.sort_by(|left, right| {
        left.0
            .total_cmp(&right.0)
            .then_with(|| left.1.total_cmp(&right.1))
    });

    let first = index(from);
    let steps = (index(to) - first).to_usize().unwrap_or(0);
    let mut rest = sorted.as_slice();

    std::iter::successors(Some(first), |at| Some(at + 1.0))
        .take(steps.saturating_add(1))
        .filter_map(|key| {
            let wall = key.mul_add(size.ms(), size.anchor());
            // The offset at the instant itself, not at the wall time read as UTC.
            let guess = offset(wall).mul_add(-MINUTE_MS, wall);
            let start_ms = offset(guess).mul_add(-MINUTE_MS, wall);
            let held = rest.partition_point(|(at, _)| *at <= key);
            let (mine, later) = rest.split_at(held);
            rest = later;
            let values: Vec<f64> = mine.iter().map(|(_, value)| *value).collect();
            // A wall time the clocks skipped is no bucket, unless a day or week starts in it.
            let skipped = values.is_empty()
                && matches!(size, Size::FiveMinutes | Size::Hour)
                && (local(start_ms) - wall).abs() > 0.5;

            (!skipped).then(|| Bucket {
                start_ms,
                wall_ms: wall,
                mean: mean(&values),
                median: median(&values),
                count: values.len(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    /// Sun 29 Mar 2026 00:00 UTC, when Europe/London moves from +0 to +1 at 01:00.
    const SPRING: f64 = 1_774_742_400_000.0;

    fn utc(_: f64) -> f64 {
        0.0
    }

    fn london(at: f64) -> f64 {
        if at >= SPRING + HOUR_MS { 60.0 } else { 0.0 }
    }

    fn counts(rows: &[Bucket]) -> Vec<(f64, usize)> {
        rows.iter()
            .map(|row| ((row.start_ms - SPRING) / HOUR_MS, row.count))
            .collect()
    }

    #[rstest]
    #[case::on_a_boundary_joins_the_later(&[1.0], &[(0.0, 0), (1.0, 1)])]
    #[case::just_before_it_joins_the_earlier(&[0.999_999], &[(0.0, 1), (1.0, 0)])]
    #[case::outside_the_range_is_dropped(&[-1.0, 3.0], &[(0.0, 0), (1.0, 0)])]
    fn puts_a_point_in_its_bucket(#[case] hours: &[f64], #[case] expected: &[(f64, usize)]) {
        let points: Vec<(f64, f64)> = hours
            .iter()
            .map(|hour| (hour.mul_add(HOUR_MS, SPRING), 1.0))
            .collect();
        let rows = buckets(
            &points,
            (SPRING, 1.5_f64.mul_add(HOUR_MS, SPRING)),
            Size::Hour,
            &utc,
        );

        assert_eq!(counts(&rows), expected);
    }

    #[rstest]
    #[case::none(&[], None, None)]
    #[case::one(&[4.0], Some(4.0), Some(4.0))]
    #[case::odd(&[9.0, 1.0, 2.0], Some(4.0), Some(2.0))]
    #[case::even(&[1.0, 2.0, 4.0, 9.0], Some(4.0), Some(3.0))]
    fn summarises_a_bucket(
        #[case] values: &[f64],
        #[case] mean: Option<f64>,
        #[case] median: Option<f64>,
    ) {
        let points: Vec<(f64, f64)> = values.iter().map(|value| (SPRING, *value)).collect();
        let rows = buckets(&points, (SPRING, SPRING), Size::Hour, &utc);

        assert_eq!((rows[0].mean, rows[0].median), (mean, median));
    }

    #[rstest]
    // The 29th is 23 hours long: 23:30 UTC on it is already the 30th.
    #[case::short_day(Size::Day, 47.0, &[(0.0, 0), (23.0, 1), (47.0, 0)])]
    // 01:00 local never happens.
    #[case::skipped_hour(Size::Hour, 2.0, &[(0.0, 0), (1.0, 0), (2.0, 0)])]
    // The week starts on Monday the 23rd.
    #[case::week(Size::Week, 24.0, &[(-144.0, 0), (23.0, 1)])]
    fn follows_local_time_across_a_clock_change(
        #[case] size: Size,
        #[case] to_hours: f64,
        #[case] expected: &[(f64, usize)],
    ) {
        let late = 23.5_f64.mul_add(HOUR_MS, SPRING);
        let rows = buckets(
            &[(late, 1.0)],
            (SPRING, to_hours.mul_add(HOUR_MS, SPRING)),
            size,
            &london,
        );

        assert_eq!(counts(&rows), expected);
    }

    #[rstest]
    #[case(HOUR_MS, "5m")]
    #[case(DAY_MS, "1h")]
    #[case(WEEK_MS, "1d")]
    #[case(DAILY_SPAN_MS + 1.0, "1w")]
    fn sizes_by_span(#[case] span: f64, #[case] label: &str) {
        assert_eq!(Size::over(span).label(), label);
    }
}
