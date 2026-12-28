//! The calendar at a fixed offset from UTC: the hour of an instant and the days a range touches.

use jiff::Timestamp;
use jiff::ZonedDateTime;
use jiff::tz::{Offset, TimeZone};

/// A calendar day in the zone, from its midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Day {
    pub midnight_ms: i64,
    /// Days after Sunday: 0 to 6.
    pub weekday: usize,
}

fn zoned(offset_minutes: i64, ms: i64) -> Option<ZonedDateTime> {
    let seconds = i32::try_from(offset_minutes.checked_mul(60)?).ok()?;
    let zone = TimeZone::fixed(Offset::from_seconds(seconds).ok()?);

    Some(
        Timestamp::from_millisecond(ms)
            .ok()?
            .to_zoned_datetime(zone),
    )
}

/// The hour of day, 0 to 23, of `ms` in the zone `offset_minutes` east of UTC; none past the calendar.
#[must_use]
pub fn hour(offset_minutes: i64, ms: i64) -> Option<i8> {
    zoned(offset_minutes, ms).map(|at| at.hour())
}

/// Each day from the one holding `from_ms` to the one holding `to_ms`.
pub fn days(offset_minutes: i64, from_ms: i64, to_ms: i64) -> impl Iterator<Item = Day> {
    let first = zoned(offset_minutes, from_ms).and_then(|at| at.start_of_day().ok());

    std::iter::successors(first, |day| day.tomorrow().ok())
        .map(|day| Day {
            midnight_ms: day.timestamp().as_millisecond(),
            weekday: usize::try_from(day.weekday().to_sunday_zero_offset()).unwrap_or(0),
        })
        .take_while(move |day| day.midnight_ms <= to_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case::utc(0, 0, Some(0))]
    #[case::east(330, 0, Some(5))]
    #[case::west(-300, 0, Some(19))]
    #[case::past_the_calendar(0, i64::MAX, None)]
    fn reads_the_local_hour(#[case] offset: i64, #[case] ms: i64, #[case] want: Option<i8>) {
        assert_eq!(hour(offset, ms), want);
    }

    #[test]
    fn walks_the_local_days_of_a_range() {
        // 1970-01-01, a Thursday, is already Friday ten hours east from 14:00 UTC
        let found: Vec<Day> = days(600, 54_000_000, 140_000_000).collect();

        assert_eq!(
            found,
            [
                Day {
                    midnight_ms: 50_400_000,
                    weekday: 5
                },
                Day {
                    midnight_ms: 136_800_000,
                    weekday: 6
                },
            ]
        );
    }
}
