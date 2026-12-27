//! The filters of `history --by calls|commands`: what `--slower-than`, `--larger-than`, `--failed` and `--retried` keep.

use serde_json::Value;

use crate::num::round_js;
use crate::report::field;

/// What a filter keeps. Each field is a condition; every one set must hold.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Criteria {
    /// Check runs only: the one outcome to list.
    pub outcome: Option<ob_table::Outcome>,
    /// Calls that took longer than this many ms.
    pub slower_than_ms: Option<f64>,
    /// Calls that failed.
    pub failed: bool,
    /// Calls the next call of the same kind repeated.
    pub retried: bool,
    /// Calls whose output was longer than this many characters.
    pub larger_than_chars: Option<f64>,
}

impl Criteria {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.slower_than_ms.is_none()
            && !self.failed
            && !self.retried
            && self.larger_than_chars.is_none()
    }
}

/// A number with an optional one-letter or one-word unit, as the filter flags take them.
fn split_number<'a>(text: &'a str, units: &[&'a str]) -> Option<(f64, &'a str)> {
    let item = text.trim();
    let end = item
        .char_indices()
        .find(|(idx, ch)| !(ch.is_ascii_digit() || (*ch == '.' && *idx > 0)))
        .map_or(item.len(), |(idx, _)| idx);
    let (digits, unit) = item.split_at(end);
    let well_formed =
        !digits.is_empty() && !digits.ends_with('.') && digits.matches('.').count() <= 1;
    let known = unit.is_empty() || units.contains(&unit);
    (well_formed && known)
        .then(|| digits.parse::<f64>().ok())
        .flatten()
        .map(|total| (total, unit))
}

/// `30s`, `1m`, `1.5h`, `500ms` or bare seconds as milliseconds; none when it is none of those.
#[must_use]
pub(crate) fn parse_duration(text: &str) -> Option<f64> {
    let (total, unit) = split_number(text, &["ms", "s", "m", "h"])?;
    let per = match unit {
        "ms" => 1.0,
        "m" => 60_000.0,
        "h" => 3_600_000.0,
        _ => 1000.0,
    };
    let ms = round_js(total * per);
    (ms > 0.0).then_some(ms)
}

/// `50k`, `2m` or a bare number as a character count; none when it is none of those.
#[must_use]
pub(crate) fn parse_size(text: &str) -> Option<f64> {
    let lower = text.to_lowercase();
    let (total, unit) = split_number(&lower, &["k", "m"])?;
    let per = match unit {
        "k" => 1000.0,
        "m" => 1_000_000.0,
        _ => 1.0,
    };
    let chars = round_js(total * per);
    (chars > 0.0).then_some(chars)
}

/// Slow is the worst run, failed is any failed run. Retried and large need single calls, so they keep nothing.
#[must_use]
pub(crate) fn commands(rows: &[Value], ch: &Criteria) -> Vec<Value> {
    if ch.retried || ch.larger_than_chars.is_some() {
        return Vec::new();
    }
    rows.iter()
        .filter(|row| {
            ch.slower_than_ms.is_none_or(|ms| field(row, "maxMs") > ms)
                && (!ch.failed || field(row, "failed") > 0.0)
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case("30s", Some(30_000.0))]
    #[case("1m", Some(60_000.0))]
    #[case("1.5h", Some(5_400_000.0))]
    #[case("500ms", Some(500.0))]
    #[case("90", Some(90_000.0))]
    #[case(" 2s ", Some(2000.0))]
    #[case("0", None)]
    #[case("1x", None)]
    #[case("", None)]
    #[case(".5s", None)]
    #[case("1.s", None)]
    #[case("1.2.3s", None)]
    fn durations(#[case] text: &str, #[case] want: Option<f64>) {
        assert_eq!(parse_duration(text), want, "{text:?}");
    }

    #[rstest]
    #[case("50k", Some(50_000.0))]
    #[case("2M", Some(2_000_000.0))]
    #[case("120", Some(120.0))]
    #[case("1.5k", Some(1500.0))]
    #[case("0k", None)]
    #[case("5s", None)]
    fn sizes(#[case] text: &str, #[case] want: Option<f64>) {
        assert_eq!(parse_size(text), want, "{text:?}");
    }
}
