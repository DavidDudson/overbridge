//! String helpers that count the way JavaScript's `padEnd`, `padStart` and `slice` do, so a row pads as the TypeScript view pads it.

/// `ms` as `5m`, `3h` or `2d`: how long ago, for a table (`ago` of `src/history-report.ts`).
#[must_use]
pub(crate) fn ago(ms: i64) -> String {
    let minutes = (ms.max(0)) / 60_000;

    if minutes < 60 {
        format!("{minutes}m")
    } else if minutes < 1440 {
        format!("{}h", minutes / 60)
    } else {
        format!("{}d", minutes / 1440)
    }
}

fn units(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

fn fill(text: &str, width: usize) -> String {
    " ".repeat(width.saturating_sub(units(text)))
}

/// `text` padded on the right to `width` UTF-16 units.
#[must_use]
pub(crate) fn pad_end(text: &str, width: usize) -> String {
    format!("{text}{}", fill(text, width))
}

/// `text` padded on the left to `width` UTF-16 units.
#[must_use]
pub(crate) fn pad_start(text: &str, width: usize) -> String {
    format!("{}{text}", fill(text, width))
}

/// The first `count` UTF-16 units of `text`; a letter that would straddle the cut is dropped.
#[must_use]
pub(crate) fn head(text: &str, count: usize) -> String {
    let mut used = 0_usize;

    text.chars()
        .take_while(|letter| {
            used = used.saturating_add(letter.len_utf16());
            used <= count
        })
        .collect()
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
    fn widths_count_utf16_units() {
        assert_eq!(pad_end("a😀", 5), "a😀  ");
        assert_eq!(pad_start("😀", 4), "  😀");
        assert_eq!(head("a😀b", 2), "a");
        assert_eq!(head("a😀b", 3), "a😀");
        assert_eq!(head("abc", 9), "abc");
    }
}
