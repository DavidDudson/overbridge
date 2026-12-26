//! Whether a usage limit will run out before it resets: the one rule the sidebar and the GUI colour by.

use serde_json::Value;

use crate::num::to_usize;
use crate::series::window_secs;

const FIVE_HOUR_SECS: f64 = 5.0 * 3600.0;
const WEEK_SECS: f64 = 7.0 * 86_400.0;
/// Usage, in percent, from which a limit is high whatever its projection.
const HIGH_PCT: f64 = 90.0;
/// Projected usage, in percent, from which a limit is high.
const HIGH_PROJECTED: f64 = 100.0;
/// Projected usage, in percent, from which a limit is medium.
const MEDIUM_PROJECTED: f64 = 75.0;
/// A window needs this share (1 in 10) elapsed before its projection is worth more than the raw usage.
const MIN_ELAPSED_SHARE: f64 = 10.0;

/// One of the two usage-limit windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitSpan {
    FiveHour,
    Weekly,
}

/// How likely the limit is to run out before it resets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outlook {
    pub risk: Risk,
    /// Whole percent used at reset; none while too little of the window has elapsed to say.
    pub projected: Option<u64>,
}

impl LimitSpan {
    /// (elapsed, left) seconds at `now_secs`. Only the weekly window is counted in `working_hours`
    /// (see [`window_secs`]): the five-hour one opens at the first message, so it falls inside use.
    #[must_use]
    pub fn progress(
        self,
        resets_at: f64,
        now_secs: f64,
        working_hours: Option<&Value>,
        offset_min: f64,
    ) -> (f64, f64) {
        let (secs, hours) = match self {
            Self::FiveHour => (FIVE_HOUR_SECS, None),
            Self::Weekly => (WEEK_SECS, working_hours),
        };

        window_secs(resets_at, secs, now_secs, hours, offset_min)
    }
}

/// The projection is `pct` carried on at the same rate to the reset. Under a tenth of the window
/// elapsed, raw usage stands in for it.
#[must_use]
pub fn outlook(pct: f64, (elapsed, left): (f64, f64)) -> Outlook {
    let total = elapsed + left;
    let projected =
        (elapsed > 0.0 && elapsed * MIN_ELAPSED_SHARE >= total).then(|| pct * total / elapsed);
    let judged = projected.unwrap_or(pct);
    let risk = if pct >= HIGH_PCT || judged >= HIGH_PROJECTED {
        Risk::High
    } else if judged >= MEDIUM_PROJECTED {
        Risk::Medium
    } else {
        Risk::Low
    };

    Outlook {
        risk,
        projected: projected.and_then(|found| u64::try_from(to_usize(found)).ok()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn risk_follows_the_projection_once_a_tenth_has_elapsed() {
        let cases = [
            (30.0, (50.0, 50.0), Risk::Low, Some(60)),
            (37.5, (50.0, 50.0), Risk::Medium, Some(75)),
            (49.8, (50.0, 50.0), Risk::Medium, Some(99)),
            (50.0, (50.0, 50.0), Risk::High, Some(100)),
            (90.0, (99.0, 1.0), Risk::High, Some(90)),
            (50.0, (9.0, 91.0), Risk::Low, None),
            (80.0, (0.0, 100.0), Risk::Medium, None),
        ];
        for (pct, progress, risk, projected) in cases {
            assert_eq!(
                outlook(pct, progress),
                Outlook { risk, projected },
                "{pct} at {progress:?}"
            );
        }
    }

    #[test]
    fn only_the_weekly_window_is_counted_in_working_hours() {
        let hours = json!({
            "days": ["sun", "mon", "tue", "wed", "thu", "fri", "sat"],
            "startMin": 0, "endMin": 720, "breaks": []
        });
        let resets = 7.0 * 86_400.0;
        let cases = [
            (LimitSpan::Weekly, (21_600.0, 280_800.0)),
            (LimitSpan::FiveHour, (0.0, 18_000.0)),
        ];
        for (span, expected) in cases {
            assert_eq!(
                span.progress(resets, 21_600.0, Some(&hours), 0.0),
                expected,
                "{span:?}"
            );
        }
    }
}
