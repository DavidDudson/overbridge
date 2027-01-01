//! Five-field cron expressions and their run times.
//!
//! Times are wall-clock times of a given zone. A time the clocks skip runs that much later, and a time they repeat
//! runs once, at its first occurrence.

use std::str::FromStr;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use thiserror::Error;

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
/// The most days each month ever has, January first.
const MONTH_DAYS: [u32; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
/// One Gregorian cycle, past which every date and weekday pairing repeats.
const SEARCH_DAYS: usize = 146_097;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CronError {
    #[error("needs 5 fields (minute hour day month weekday), got {0}")]
    Fields(usize),
    #[error("bad {field} `{text}`")]
    Field { field: &'static str, text: String },
    #[error("never runs: no listed month has a listed day")]
    Never,
}

/// The shape of one field: its name, range and the names its values may be written as.
#[derive(Clone, Copy)]
struct Spec {
    field: &'static str,
    min: u32,
    max: u32,
    names: &'static [&'static str],
}

impl Spec {
    const fn new(field: &'static str, min: u32, max: u32) -> Self {
        Self {
            field,
            min,
            max,
            names: &[],
        }
    }

    const fn named(self, names: &'static [&'static str]) -> Self {
        Self { names, ..self }
    }

    fn value(self, text: &str) -> Option<u32> {
        let named = self
            .names
            .iter()
            .zip(self.min..)
            .find_map(|(name, value)| name.eq_ignore_ascii_case(text).then_some(value));

        named
            .or_else(|| {
                text.bytes()
                    .all(|byte| byte.is_ascii_digit())
                    .then(|| text.parse().ok())
                    .flatten()
            })
            .filter(|value| (self.min..=self.max).contains(value))
    }

    /// The values of one list entry (`*`, `a`, `a-b`, each with an optional `/step`) as bits.
    fn entry(self, text: &str) -> Option<u64> {
        let (range, step) = match text.split_once('/') {
            Some((range, step)) => (
                range,
                Some(step.parse::<usize>().ok().filter(|by| *by > 0)?),
            ),
            None => (text, None),
        };
        let (low, high) = match (range, range.split_once('-')) {
            ("*", _) => (self.min, self.max),
            (_, Some((low, high))) => (self.value(low)?, self.value(high)?),
            // `a/n` counts from `a` to the end.
            _ => {
                let low = self.value(range)?;

                (low, step.map_or(low, |_| self.max))
            }
        };

        (low <= high).then(|| {
            (low..=high)
                .step_by(step.unwrap_or(1))
                .fold(0, |bits, value| bits | 1 << value)
        })
    }

    fn bits(self, text: &str) -> Result<u64, CronError> {
        text.split(',')
            .try_fold(0, |bits, part| self.entry(part).map(|more| bits | more))
            .ok_or_else(|| CronError::Field {
                field: self.field,
                text: text.to_owned(),
            })
    }
}

const fn has(bits: u64, value: u32) -> bool {
    bits & (1 << value) != 0
}

/// A parsed expression: one bit per allowed value of each field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    /// Sunday is bit 0.
    weekdays: u64,
    /// Both day fields are restricted, so a date matching either one runs, as cron does.
    either_day: bool,
}

impl FromStr for Cron {
    type Err = CronError;

    fn from_str(text: &str) -> Result<Self, CronError> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let &[minute, hour, day, month, weekday] = words.as_slice() else {
            return Err(CronError::Fields(words.len()));
        };
        let weekdays = Spec::new("weekday", 0, 7).named(&WEEKDAYS).bits(weekday)?;
        let cron = Self {
            minutes: Spec::new("minute", 0, 59).bits(minute)?,
            hours: Spec::new("hour", 0, 23).bits(hour)?,
            days: Spec::new("day of month", 1, 31).bits(day)?,
            months: Spec::new("month", 1, 12).named(&MONTHS).bits(month)?,
            // 7 is Sunday too.
            weekdays: (weekdays | (weekdays >> 7)) & 0x7f,
            either_day: !day.starts_with('*') && !weekday.starts_with('*'),
        };

        if cron.ever_runs() {
            Ok(cron)
        } else {
            Err(CronError::Never)
        }
    }
}

impl Cron {
    fn ever_runs(&self) -> bool {
        self.either_day
            || (1..)
                .zip(MONTH_DAYS)
                .filter(|(month, _)| has(self.months, *month))
                .any(|(_, most)| (1..=most).any(|day| has(self.days, day)))
    }

    fn runs_on(&self, date: Date) -> bool {
        let day = has(self.days, date.day().unsigned_abs().into());
        let weekday = has(
            self.weekdays,
            date.weekday().to_sunday_zero_offset().unsigned_abs().into(),
        );
        let either = if self.either_day {
            day || weekday
        } else {
            day && weekday
        };

        has(self.months, date.month().unsigned_abs().into()) && either
    }

    /// Every run of one date, in no promised order.
    fn times_on<'a>(
        &'a self,
        date: Date,
        zone: &'a TimeZone,
    ) -> impl Iterator<Item = Timestamp> + 'a {
        (0..24_i8)
            .filter(|hour| has(self.hours, hour.unsigned_abs().into()))
            .flat_map(move |hour| {
                (0..60_i8)
                    .filter(|minute| has(self.minutes, minute.unsigned_abs().into()))
                    .filter_map(move |minute| zone.to_timestamp(date.at(hour, minute, 0, 0)).ok())
            })
    }

    /// The first run later than `now`; none only past the last date jiff holds.
    #[must_use]
    pub fn next_after(&self, now: Timestamp, zone: &TimeZone) -> Option<Timestamp> {
        let today = zone.to_datetime(now).date();
        // Yesterday too: a skipped time of its last hour runs today.
        let from = today.yesterday().unwrap_or(today);

        std::iter::successors(Some(from), |date| date.tomorrow().ok())
            .take(SEARCH_DAYS)
            .filter(|date| self.runs_on(*date))
            // A clock jump can carry a run past midnight, behind the next date's.
            .filter_map(|date| self.times_on(date, zone).filter(|time| *time > now).min())
            .take(2)
            .min()
    }

    /// The latest run at or before `now`; none only before the first date jiff holds.
    #[must_use]
    pub fn last_at_or_before(&self, now: Timestamp, zone: &TimeZone) -> Option<Timestamp> {
        let today = zone.to_datetime(now).date();

        std::iter::successors(Some(today), |date| date.yesterday().ok())
            .take(SEARCH_DAYS)
            .filter(|date| self.runs_on(*date))
            .filter_map(|date| self.times_on(date, zone).filter(|time| *time <= now).max())
            .take(2)
            .max()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    /// Pyongyang's clocks jumped from 23:30 on 2018-05-04 to midnight, so that day's 23:45 ran at 00:15.
    #[rstest]
    #[case::before_both("2018-05-04T14:31:00Z", "2018-05-04T14:30:00Z", "2018-05-04T15:00:00Z")]
    #[case::after_both("2018-05-04T15:20:00Z", "2018-05-04T15:15:00Z", "2018-05-04T15:45:00Z")]
    fn a_run_carried_past_midnight_keeps_its_order(
        #[case] now: &str,
        #[case] last: &str,
        #[case] next: &str,
    ) {
        let cron: Cron = "0,45 0,23 * * *".parse().unwrap();
        let zone = TimeZone::get("Asia/Pyongyang").unwrap();

        assert_eq!(cron.last_at_or_before(at(now), &zone), Some(at(last)));
        assert_eq!(cron.next_after(at(now), &zone), Some(at(next)));
    }

    /// 2027-01-01 is a Friday.
    #[rstest]
    #[case::daily(
        "30 2 * * *",
        "2027-01-01T06:00:00Z",
        "2027-01-01T02:30:00Z",
        "2027-01-02T02:30:00Z"
    )]
    #[case::on_the_minute(
        "0 6 * * *",
        "2027-01-01T06:00:00Z",
        "2027-01-01T06:00:00Z",
        "2027-01-02T06:00:00Z"
    )]
    #[case::step(
        "*/20 * * * *",
        "2027-01-01T06:05:00Z",
        "2027-01-01T06:00:00Z",
        "2027-01-01T06:20:00Z"
    )]
    #[case::weekdays(
        "0 9 * * mon-fri",
        "2027-01-02T12:00:00Z",
        "2027-01-01T09:00:00Z",
        "2027-01-04T09:00:00Z"
    )]
    #[case::seven_is_sunday(
        "0 0 * * 7",
        "2027-01-01T06:00:00Z",
        "2026-12-27T00:00:00Z",
        "2027-01-03T00:00:00Z"
    )]
    #[case::either_day(
        "0 0 13 * fri",
        "2027-01-09T00:00:00Z",
        "2027-01-08T00:00:00Z",
        "2027-01-13T00:00:00Z"
    )]
    #[case::leap_day(
        "0 0 29 feb *",
        "2027-01-01T06:00:00Z",
        "2024-02-29T00:00:00Z",
        "2028-02-29T00:00:00Z"
    )]
    #[case::leap_sunday(
        "0 0 29 feb */7",
        "2027-01-01T06:00:00Z",
        "2004-02-29T00:00:00Z",
        "2032-02-29T00:00:00Z"
    )]
    fn the_last_and_next_runs_in_utc(
        #[case] expression: &str,
        #[case] now: &str,
        #[case] last: &str,
        #[case] next: &str,
    ) {
        let cron: Cron = expression.parse().unwrap();
        let zone = TimeZone::UTC;

        assert_eq!(cron.last_at_or_before(at(now), &zone), Some(at(last)));
        assert_eq!(cron.next_after(at(now), &zone), Some(at(next)));
    }

    /// US eastern rules: clocks jump 02:00 to 03:00 on 2027-03-14 and fall 02:00 to 01:00 on 2027-11-07.
    #[rstest]
    #[case::zone_offset("0 12 * * *", "2027-01-01T00:00:00Z", "2027-01-01T17:00:00Z")]
    #[case::skipped_runs_later("30 2 * * *", "2027-03-14T05:00:00Z", "2027-03-14T07:30:00Z")]
    #[case::repeated_runs_first("30 1 * * *", "2027-11-07T04:00:00Z", "2027-11-07T05:30:00Z")]
    #[case::repeated_runs_once("30 1 * * *", "2027-11-07T05:30:00Z", "2027-11-08T06:30:00Z")]
    fn the_next_run_follows_the_zone(
        #[case] expression: &str,
        #[case] now: &str,
        #[case] next: &str,
    ) {
        let cron: Cron = expression.parse().unwrap();
        let zone = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();

        assert_eq!(cron.next_after(at(now), &zone), Some(at(next)));
    }

    #[rstest]
    #[case("* * * *", "needs 5 fields (minute hour day month weekday), got 4")]
    #[case("@daily", "needs 5 fields (minute hour day month weekday), got 1")]
    #[case("60 * * * *", "bad minute `60`")]
    #[case("* 5-2 * * *", "bad hour `5-2`")]
    #[case("* * 0 * *", "bad day of month `0`")]
    #[case("* * * foo *", "bad month `foo`")]
    #[case("* * * * */0", "bad weekday `*/0`")]
    #[case("1, * * * *", "bad minute `1,`")]
    #[case("0 0 30 2 *", "never runs: no listed month has a listed day")]
    fn a_bad_expression_says_why(#[case] expression: &str, #[case] why: &str) {
        let error = expression.parse::<Cron>().unwrap_err();

        assert_eq!(error.to_string(), why);
    }
}
