//! Parses the ISO times the views read.

/// Epoch ms of an ISO 8601 UTC time such as `2025-10-09T08:53:20.000Z`; none for anything else.
#[must_use]
pub fn parse_iso(text: &str) -> Option<f64> {
    ob_time::parse_utc_ms(text).map(crate::num::to_f64)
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
