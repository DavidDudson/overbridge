//! Minimal RFC 3339 reading, so the crate needs no date dependency.

/// Days from 1970-01-01 to the given civil date (proleptic Gregorian).
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn num(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Milliseconds since the epoch for `YYYY-MM-DDTHH:MM:SS[.fff]Z`, the form GraphQL's `resetAt` has.
pub fn parse_utc(text: &str) -> Option<u64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut parts = date.split('-');
    let (year, month, day) = (
        num(parts.next()?)?,
        num(parts.next()?)?,
        num(parts.next()?)?,
    );
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (clock, frac) = time.split_once('.').unwrap_or((time, ""));
    let mut hms = clock.split(':');
    let (hour, min, sec) = (num(hms.next()?)?, num(hms.next()?)?, num(hms.next()?)?);
    if hms.next().is_some() || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let millis = if frac.is_empty() {
        0
    } else {
        num(&frac
            .chars()
            .chain(std::iter::repeat('0'))
            .take(3)
            .collect::<String>())?
    };
    let secs = days_from_civil(year, month, day) * 86_400 + hour * 3600 + min * 60 + sec;
    u64::try_from(secs * 1000 + millis).ok()
}

/// The civil date of a day count since 1970-01-01.
const fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, day)
}

/// `YYYY-MM-DD` (UTC) of a time in milliseconds since the epoch.
pub(crate) fn date_text(ms: u64) -> String {
    let (year, month, day) = civil_from_days(i64::try_from(ms / 86_400_000).unwrap_or(0));
    format!("{year:04}-{month:02}-{day:02}")
}

/// What JavaScript's `toISOString` prints for a time in milliseconds since the epoch.
pub(crate) fn iso_text(ms: u64) -> String {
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
pub(crate) fn clock_text(ms: u64) -> String {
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
