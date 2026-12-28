//! Ages look like `5m`, `3h`, `2d`.

/// UTC only (`2026-12-10T12:00:00Z`, optional fraction); none for any other form.
#[must_use]
pub fn parse_iso_ms(text: &str) -> Option<i64> {
    ob_time::parse_utc_ms(text)
}

/// Empty for an unreadable or future date.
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
