//! `Date.parse` for the ISO times the views read.
use ob_fs::f64_from_i64;

/// Epoch ms of an ISO 8601 UTC time such as `2025-10-09T08:53:20.000Z` (the form `Date.prototype.toISOString` writes); none for anything else.
#[must_use]
pub fn parse_iso(text: &str) -> Option<f64> {
    let right = text.as_bytes();
    let digits = |from: usize, len: usize| -> Option<i64> {
        let part = text.get(from..from.saturating_add(len))?;
        if part.bytes().all(|ch| ch.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    if right.len() < 20
        || right.get(4) != Some(&b'-')
        || right.get(7) != Some(&b'-')
        || right.get(10) != Some(&b'T')
        || right.get(13) != Some(&b':')
        || right.get(16) != Some(&b':')
    {
        return None;
    }
    let (year, month, day) = (digits(0, 4)?, digits(5, 2)?, digits(8, 2)?);
    let (hour, minute, second) = (digits(11, 2)?, digits(14, 2)?, digits(17, 2)?);
    let mut at = 19;
    let mut millis = 0;
    if right.get(at) == Some(&b'.') {
        let frac_start = at.saturating_add(1);
        let end = right
            .iter()
            .skip(frac_start)
            .position(|ch| !ch.is_ascii_digit())
            .map_or(right.len(), |path| frac_start.saturating_add(path));
        let frac = text.get(frac_start..end)?;
        millis = format!("{frac:0<3}").get(..3)?.parse::<i64>().ok()?;
        at = end;
    }
    if text.get(at..) != Some("Z") {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let secs = days
        .saturating_mul(24)
        .saturating_add(hour)
        .saturating_mul(60)
        .saturating_add(minute)
        .saturating_mul(60)
        .saturating_add(second);
    Some(f64_from_i64(
        secs.saturating_mul(1000).saturating_add(millis),
    ))
}

/// Days since the epoch of a civil date (Howard Hinnant's algorithm).
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let other = if month <= 2 {
        year.saturating_sub(1)
    } else {
        year
    };
    let era = other.div_euclid(400);
    let yoe = other.saturating_sub(era.saturating_mul(400));
    let mp = month.saturating_add(9) % 12;
    let doy = mp
        .saturating_mul(153)
        .saturating_add(2)
        .div_euclid(5)
        .saturating_add(day)
        .saturating_sub(1);
    let doe = yoe
        .saturating_mul(365)
        .saturating_add(yoe / 4)
        .saturating_sub(yoe / 100)
        .saturating_add(doy);
    era.saturating_mul(146_097)
        .saturating_add(doe)
        .saturating_sub(719_468)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_to_iso_string_writes() {
        assert_eq!(
            parse_iso("2025-10-09T08:53:20.000Z"),
            Some(1_760_000_000_000.0)
        );
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(parse_iso("2025-10-09"), None);
    }
}
