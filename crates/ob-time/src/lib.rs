//! RFC 3339 reading (through `jiff`) and the UTC text forms the cache files use.

/// Milliseconds since the epoch for `YYYY-MM-DDTHH:MM:SS[.fff]Z`, the form GraphQL's `resetAt` has.
#[must_use]
pub fn parse_utc(text: &str) -> Option<u64> {
    if !text.ends_with('Z')
        || text.as_bytes().get(10) != Some(&b'T')
        || text.as_bytes().get(16) != Some(&b':')
    {
        return None;
    }

    let stamp: jiff::Timestamp = text.parse().ok()?;
    u64::try_from(stamp.as_millisecond()).ok()
}

/// The civil date of a day count since 1970-01-01.
const fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days.saturating_add(719_468);
    let era = shifted.div_euclid(146_097);
    let doe = shifted.saturating_sub(era.saturating_mul(146_097));
    let yoe = doe
        .saturating_sub(doe / 1460)
        .saturating_add(doe / 36_524)
        .saturating_sub(doe / 146_096)
        / 365;
    let doy = doe.saturating_sub(
        yoe.saturating_mul(365)
            .saturating_add(yoe / 4)
            .saturating_sub(yoe / 100),
    );
    let mp = doy.saturating_mul(5).saturating_add(2) / 153;
    let day = doy
        .saturating_sub(mp.saturating_mul(153).saturating_add(2) / 5)
        .saturating_add(1);
    let month = if mp < 10 {
        mp.saturating_add(3)
    } else {
        mp.saturating_sub(9)
    };
    let year = yoe
        .saturating_add(era.saturating_mul(400))
        .saturating_add(if month <= 2 { 1 } else { 0 });
    (year, month, day)
}

/// `YYYY-MM-DD` (UTC) of a time in milliseconds since the epoch.
#[must_use]
pub fn date_text(ms: u64) -> String {
    let (year, month, day) = civil_from_days(i64::try_from(ms / 86_400_000).unwrap_or(0));
    format!("{year:04}-{month:02}-{day:02}")
}

/// What JavaScript's `toISOString` prints for a time in milliseconds since the epoch.
#[must_use]
pub fn iso_text(ms: u64) -> String {
    let day_ms = ms % 86_400_000;
    format!(
        "{}T{:02}:{:02}:{:02}.{:03}Z",
        date_text(ms),
        day_ms / 3_600_000,
        day_ms / 60_000 % 60,
        day_ms / 1000 % 60,
        day_ms % 1000
    )
}

/// `HH:MM:SS` (UTC) of a time in milliseconds since the epoch.
#[must_use]
pub fn clock_text(ms: u64) -> String {
    let secs = ms / 1000 % 86_400;
    format!(
        "{:02}:{:02}:{:02} UTC",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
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

    #[test]
    fn formats_clock() {
        assert_eq!(clock_text(1_797_330_615_000), "10:30:15 UTC");
    }
}
