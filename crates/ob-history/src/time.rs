//! `Date.parse` for the ISO times the views read.

/// Epoch ms of an ISO 8601 UTC time such as `2025-10-09T08:53:20.000Z` (the form `Date.prototype.toISOString` writes); none for anything else.
#[must_use]
pub fn parse_iso(text: &str) -> Option<f64> {
    let b = text.as_bytes();
    let digits = |from: usize, len: usize| -> Option<i64> {
        let part = text.get(from..from + len)?;
        if part.bytes().all(|c| c.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    if b.len() < 20
        || b.get(4) != Some(&b'-')
        || b.get(7) != Some(&b'-')
        || b.get(10) != Some(&b'T')
        || b.get(13) != Some(&b':')
        || b.get(16) != Some(&b':')
    {
        return None;
    }
    let (year, month, day) = (digits(0, 4)?, digits(5, 2)?, digits(8, 2)?);
    let (hour, minute, second) = (digits(11, 2)?, digits(14, 2)?, digits(17, 2)?);
    let mut at = 19;
    let mut millis = 0;
    if b.get(at) == Some(&b'.') {
        let end = b
            .iter()
            .skip(at + 1)
            .position(|c| !c.is_ascii_digit())
            .map_or(b.len(), |p| at + 1 + p);
        let frac = text.get(at + 1..end)?;
        millis = format!("{frac:0<3}").get(..3)?.parse::<i64>().ok()?;
        at = end;
    }
    if text.get(at..) != Some("Z") {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    #[expect(clippy::cast_precision_loss, reason = "epoch ms is below 2^53")]
    Some(((((days * 24 + hour) * 60 + minute) * 60 + second) * 1000 + millis) as f64)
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
