//! Number helpers the card text shares.

/// Whole units of `value`, never below zero.
pub(crate) fn whole(value: f64) -> u64 {
    format!("{:.0}", value.floor().max(0.0))
        .parse()
        .unwrap_or(0)
}
