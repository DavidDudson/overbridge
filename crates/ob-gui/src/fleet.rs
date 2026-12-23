//! What the fleet components show, worked out without a window.

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// How long ago something last changed, in its largest whole unit.
pub(crate) fn age(secs: u64) -> String {
    match secs {
        0..MINUTE => "now".to_owned(),
        MINUTE..HOUR => format!("{}m", secs / MINUTE),
        HOUR..DAY => format!("{}h", secs / HOUR),
        _ => format!("{}d", secs / DAY),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn an_age_reads_in_its_largest_whole_unit() {
        let cases = [
            (0, "now"),
            (59, "now"),
            (60, "1m"),
            (3_599, "59m"),
            (3_600, "1h"),
            (86_399, "23h"),
            (86_400, "1d"),
            (900_000, "10d"),
        ];

        for (secs, shown) in cases {
            assert_eq!(age(secs), shown, "{secs}s");
        }
    }
}
