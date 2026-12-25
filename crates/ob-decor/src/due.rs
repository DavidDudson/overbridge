//! When a decorator's run is due.

/// Holds even when the input keeps changing or a run exits at once.
pub const MIN_RUN_GAP_MS: f64 = 5_000.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Started {
    pub key: String,
    pub at: f64,
}

/// Due when never stamped, stamped an interval ago, or stamped further ahead than an interval (a clock that stepped back).
#[must_use]
pub fn is_due(at: Option<f64>, now: f64, interval_ms: f64) -> bool {
    at.is_none_or(|stamp| {
        !stamp.is_finite() || now - stamp >= interval_ms || stamp - now > interval_ms
    })
}

/// Due when never started, the input changed, the last start is `refresh_ms` old, or a refresh was asked for at or after it;
/// never within `MIN_RUN_GAP_MS` of the last start.
#[must_use]
pub fn run_due(
    last: Option<&Started>,
    key: &str,
    now: f64,
    refresh_ms: f64,
    refresh_at: Option<f64>,
) -> bool {
    let Some(last) = last else {
        return true;
    };

    if !is_due(Some(last.at), now, MIN_RUN_GAP_MS) {
        return false;
    }

    if refresh_at.is_some_and(|asked| asked >= last.at) {
        return true;
    }

    last.key != key || is_due(Some(last.at), now, refresh_ms)
}
