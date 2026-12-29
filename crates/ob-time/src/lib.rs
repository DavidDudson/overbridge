//! RFC 3339 reading, the UTC text forms the cache files use and the local UTC offset, all through `jiff`.

pub mod age;
pub mod duration;
pub mod local;
pub mod span;

pub use jiff::SignedDuration;
use jiff::Timestamp;
use jiff::tz::TimeZone;

/// Milliseconds since the epoch for `YYYY-MM-DDTHH:MM:SS[.fff]Z`, the form GraphQL's `resetAt` has; negative before 1970.
#[must_use]
pub fn parse_utc_ms(text: &str) -> Option<i64> {
    if !text.ends_with('Z')
        || text.as_bytes().get(10) != Some(&b'T')
        || text.as_bytes().get(16) != Some(&b':')
    {
        return None;
    }

    text.parse::<Timestamp>()
        .ok()
        .map(Timestamp::as_millisecond)
}

/// [`parse_utc_ms`] for a time since 1970.
#[must_use]
pub fn parse_utc(text: &str) -> Option<u64> {
    parse_utc_ms(text).and_then(|ms| u64::try_from(ms).ok())
}

/// What JavaScript's `toISOString` prints; none for a time it writes with a signed year, or past jiff's range.
#[must_use]
pub fn iso_ms(ms: i64) -> Option<String> {
    Timestamp::from_millisecond(ms)
        .ok()
        .map(|stamp| format!("{stamp:.3}"))
        .filter(|text| !text.starts_with('-'))
}

/// The time of a count of milliseconds, held to the last one jiff can print.
fn stamp(ms: u64) -> Timestamp {
    i64::try_from(ms)
        .ok()
        .and_then(|ms| Timestamp::from_millisecond(ms).ok())
        .unwrap_or(Timestamp::MAX)
}

/// `YYYY-MM-DD` (UTC) of a time in milliseconds since the epoch.
#[must_use]
pub fn date_text(ms: u64) -> String {
    stamp(ms).strftime("%Y-%m-%d").to_string()
}

/// What JavaScript's `toISOString` prints for a time in milliseconds since the epoch.
#[must_use]
pub fn iso_text(ms: u64) -> String {
    format!("{:.3}", stamp(ms))
}

/// `HH:MM:SS` (UTC) of a time in milliseconds since the epoch.
#[must_use]
pub fn clock_text(ms: u64) -> String {
    stamp(ms).strftime("%H:%M:%S UTC").to_string()
}

/// [`offset_minutes`] now.
#[must_use]
pub fn local_offset_minutes(tz: Option<&str>) -> i32 {
    offset_at(tz, Timestamp::now())
}

/// Minutes east of UTC at `at_ms` of the zone a `TZ` value names, as `date` reads it; `None` for `tz` is the system
/// zone. UTC when the zone cannot be read.
#[must_use]
pub fn offset_minutes(tz: Option<&str>, at_ms: u64) -> i32 {
    offset_at(tz, stamp(at_ms))
}

fn offset_at(tz: Option<&str>, at: Timestamp) -> i32 {
    TimeZone::try_system_with_tz_env(tz.map(str::as_bytes))
        .map_or(0, |zone| zone.to_offset(at).seconds() / 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case("1970-01-01T00:00:00Z", Some(0))]
    #[case("2026-12-15T10:30:15Z", Some(1_797_330_615_000))]
    #[case("2026-12-15T10:30:15.250Z", Some(1_797_330_615_250))]
    #[case("2024-02-29T00:00:00Z", Some(1_709_164_800_000))]
    #[case("2026-12-15T10:30:15+01:00", None)]
    #[case("2026-13-15T10:30:15Z", None)]
    #[case("2026-02-30T10:30:15Z", None)]
    #[case("2026-12-15T10:30Z", None)]
    #[case("2026-12-15t10:30:15Z", None)]
    #[case("2026-12-15 10:30:15Z", None)]
    #[case("1969-12-31T23:59:59Z", None)]
    #[case("soon", None)]
    #[case("", None)]
    fn parses_resets(#[case] text: &str, #[case] ms: Option<u64>) {
        assert_eq!(parse_utc(text), ms);
    }

    #[rstest]
    #[case(0, "1970-01-01T00:00:00.000Z")]
    #[case(1_797_330_615_250, "2026-12-15T10:30:15.250Z")]
    #[case(1_709_164_800_000, "2024-02-29T00:00:00.000Z")]
    fn formats_iso(#[case] ms: u64, #[case] text: &str) {
        assert_eq!(iso_text(ms), text);
        assert_eq!(parse_utc(text), Some(ms));
        assert_eq!(date_text(ms), text.split('T').next().unwrap_or(""));
    }

    #[rstest]
    #[case::half_hour_east(Some("IST-5:30"), 0, 330)]
    #[case::west(Some("EST5"), 0, -300)]
    #[case::summer(Some("EST5EDT,M3.2.0,M11.1.0"), 1_783_000_000_000, -240)]
    #[case::empty_is_utc(Some(""), 0, 0)]
    #[case::unknown_is_utc(Some("No/Such_Zone"), 0, 0)]
    fn reads_the_offset_of_a_tz_value(
        #[case] tz: Option<&str>,
        #[case] at_ms: u64,
        #[case] minutes: i32,
    ) {
        assert_eq!(offset_minutes(tz, at_ms), minutes);
    }

    #[rstest]
    #[case(-1, Some("1969-12-31T23:59:59.999Z"))]
    #[case(i64::MAX, None)]
    #[case(-100_000_000_000_000, None)]
    fn formats_signed_times(#[case] ms: i64, #[case] text: Option<&str>) {
        assert_eq!(iso_ms(ms).as_deref(), text);
    }

    #[test]
    fn formats_clock() {
        assert_eq!(clock_text(1_797_330_615_000), "10:30:15 UTC");
    }
}
