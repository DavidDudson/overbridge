//! The few clock readings the PR lists draw: an ISO time as milliseconds and an age as `5m`, `3h`, `2d`.

const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let shifted = if month <= 2 {
        year.saturating_sub(1)
    } else {
        year
    };
    let era = shifted.div_euclid(400);
    let year_of_era = shifted.rem_euclid(400);
    let month_index = month.saturating_add(9).rem_euclid(12);
    let day_of_year = 153_i64
        .saturating_mul(month_index)
        .saturating_add(2)
        .saturating_div(5)
        .saturating_add(day)
        .saturating_sub(1);
    let day_of_era = year_of_era
        .saturating_mul(365)
        .saturating_add(year_of_era.saturating_div(4))
        .saturating_sub(year_of_era.saturating_div(100))
        .saturating_add(day_of_year);

    era.saturating_mul(146_097)
        .saturating_add(day_of_era)
        .saturating_sub(719_468)
}

fn field(text: &str, from: usize, to: usize) -> Option<i64> {
    text.get(from..to)?.parse().ok()
}

/// An ISO time in UTC (`2026-12-10T12:00:00Z`, with optional fraction) as milliseconds since the epoch; none for any other form.
#[must_use]
pub fn parse_iso_ms(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();

    if bytes.len() < 20 || !text.ends_with('Z') || bytes.get(10) != Some(&b'T') {
        return None;
    }

    let days = days_from_civil(field(text, 0, 4)?, field(text, 5, 7)?, field(text, 8, 10)?);
    let seconds = days
        .saturating_mul(86_400)
        .saturating_add(field(text, 11, 13)?.saturating_mul(3600))
        .saturating_add(field(text, 14, 16)?.saturating_mul(60))
        .saturating_add(field(text, 17, 19)?);
    let millis = match text.get(19..text.len().saturating_sub(1))? {
        "" => 0,
        fraction => {
            let digits = fraction.strip_prefix('.')?;
            let padded = format!("{digits:0<3}");

            padded.get(..3)?.parse().ok()?
        }
    };

    Some(seconds.saturating_mul(1000).saturating_add(millis))
}

/// Age as `5m`, `3h`, `2d`; empty for an unreadable or future date.
#[must_use]
pub fn age(iso: &str, now_ms: i64) -> String {
    let Some(then) = parse_iso_ms(iso) else {
        return String::new();
    };
    let elapsed = now_ms.saturating_sub(then);

    if elapsed < 0 {
        return String::new();
    }

    let minutes = elapsed / 60_000;

    if minutes < 60 {
        format!("{minutes}m")
    } else if minutes < 60 * 24 {
        format!("{}h", minutes / 60)
    } else {
        format!("{}d", minutes / 60 / 24)
    }
}
