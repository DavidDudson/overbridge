//! Small text and time-span helpers of the fold.

/// A non-empty string, as a JavaScript truthiness test sees it.
pub(super) fn truthy(text: Option<&String>) -> Option<&str> {
    text.map(String::as_str).filter(|text| !text.is_empty())
}

/// Total length covered by `spans`, counting overlapping time once.
pub(super) fn union_ms(spans: &[(f64, f64)]) -> f64 {
    let mut sorted = spans.to_vec();
    sorted.sort_by(|first, second| first.0.total_cmp(&second.0));
    let mut total = 0.0;
    let mut end = f64::NEG_INFINITY;
    for (from, to) in sorted {
        if to <= end {
            continue;
        }
        total += to - from.max(end);
        end = to;
    }
    total
}
