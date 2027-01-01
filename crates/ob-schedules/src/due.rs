//! What each schedule has already done, and whether one is due now.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::Cron;

/// What is kept for one schedule between looks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    /// The expression and time zone `handled_at_secs` was worked out for.
    pub spec: String,
    /// The latest due time dealt with, in seconds since the epoch.
    pub handled_at_secs: i64,
    /// The workspace of the last run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws: Option<String>,
}

/// What a schedule owes at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// A new or edited schedule: it waits for its next due time.
    New,
    Waiting,
    /// The latest due time not dealt with; earlier missed ones are covered by this one run.
    At(Timestamp),
}

impl Due {
    #[must_use]
    pub fn of(
        prior: Option<&Mark>,
        spec: &str,
        cron: &Cron,
        zone: &TimeZone,
        now: Timestamp,
    ) -> Self {
        let Some(mark) = prior.filter(|mark| mark.spec == spec) else {
            return Self::New;
        };

        cron.last_at_or_before(now, zone)
            .filter(|at| at.as_second() > mark.handled_at_secs)
            .map_or(Self::Waiting, Self::At)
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

    #[rstest]
    #[case::before_the_next_time("daily", "2027-01-01T23:00:00Z", None)]
    #[case::on_time("daily", "2027-01-02T03:00:00Z", Some("2027-01-02T03:00:00Z"))]
    #[case::many_missed("daily", "2027-01-09T12:00:00Z", Some("2027-01-09T03:00:00Z"))]
    fn only_the_latest_missed_time_is_due(
        #[case] spec: &str,
        #[case] now: &str,
        #[case] expected: Option<&str>,
    ) {
        let cron: Cron = "0 3 * * *".parse().unwrap();
        let mark = Mark {
            spec: "daily".to_owned(),
            handled_at_secs: at("2027-01-01T03:00:00Z").as_second(),
            ws: None,
        };

        let due = Due::of(Some(&mark), spec, &cron, &TimeZone::UTC, at(now));

        assert_eq!(due, expected.map_or(Due::Waiting, |text| Due::At(at(text))));
    }

    #[test]
    fn a_new_or_edited_schedule_does_not_run_at_once() {
        let cron: Cron = "0 3 * * *".parse().unwrap();
        let old = Mark {
            spec: "hourly".to_owned(),
            handled_at_secs: 0,
            ws: None,
        };
        let now = at("2027-01-01T12:00:00Z");

        let seen =
            [None, Some(&old)].map(|prior| Due::of(prior, "daily", &cron, &TimeZone::UTC, now));

        assert_eq!(seen, [Due::New, Due::New]);
    }
}
