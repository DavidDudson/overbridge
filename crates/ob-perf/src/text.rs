//! Ages, and padding and cuts by terminal columns.

#[must_use]
pub(crate) fn ago(ms: i64) -> String {
    ob_time::age::MINUTES.ms(ms)
}

pub(crate) use ob_termtext::{cell as pad_end, pad_start};

/// A wide letter straddling the cut is dropped.
#[must_use]
pub(crate) fn head(text: &str, count: usize) -> String {
    ob_termtext::clip(text, count).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn ago_steps_through_minutes_hours_days() {
        let cases = [
            (-5, "0m"),
            (59_999, "0m"),
            (300_000, "5m"),
            (3_540_000, "59m"),
            (3_600_000, "1h"),
            (86_340_000, "23h"),
            (86_400_000, "1d"),
        ];

        for (ms, want) in cases {
            assert_eq!(ago(ms), want);
        }
    }

    #[test]
    fn widths_count_columns() {
        assert_eq!(pad_end("a😀", 5), "a😀  ");
        assert_eq!(pad_start("😀", 4), "  😀");
        assert_eq!(head("a😀b", 2), "a");
        assert_eq!(head("a😀b", 3), "a😀");
        assert_eq!(head("abc", 9), "abc");
        assert_eq!(pad_end("界", 4), "界  ");
    }
}
