//! Claude's usage limits as its statusline wrote them to `<meta>/limits.json`, and which of them still hold.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::gauge::percent;

/// Limits last written longer ago than this are unknown.
const LIMITS_STALE_MS: f64 = 6.0 * 3_600_000.0;

/// One window: how much is used and when it resets (epoch seconds).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    pub pct: f64,
    pub resets_at: f64,
}

impl Limit {
    /// The share used, as a whole percent from 0 through 100.
    #[must_use]
    pub fn percent(self) -> u64 {
        percent(self.pct)
    }

    /// The reset time in epoch milliseconds; 0 for a time that is none.
    #[must_use]
    pub fn resets_at_ms(self) -> u64 {
        Duration::try_from_secs_f64(self.resets_at)
            .ok()
            .and_then(|since| u64::try_from(since.as_millis()).ok())
            .unwrap_or(0)
    }
}

/// When the limits were written (epoch milliseconds), and the two windows.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    #[serde(default)]
    pub at: f64,
    #[serde(default)]
    pub five_hour: Option<Limit>,
    #[serde(default)]
    pub weekly: Option<Limit>,
}

fn number(map: &Map<String, Value>, key: &str) -> Option<f64> {
    map.get(key).and_then(Value::as_f64)
}

fn limit(raw: Option<&Value>) -> Option<Limit> {
    let map = raw?.as_object()?;

    Some(Limit {
        pct: number(map, "pct")?,
        resets_at: number(map, "resetsAt")?,
    })
}

impl Limits {
    /// The limits of a parsed `limits.json`; none when it is not an object. A window that does not read is left out.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<Self> {
        let map = value.as_object()?;

        Some(Self {
            at: number(map, "at").unwrap_or(0.0),
            five_hour: limit(map.get("fiveHour")),
            weekly: limit(map.get("weekly")),
        })
    }

    /// The windows that still hold at `now` (epoch milliseconds): none from a stale reading, nor one that has reset.
    #[must_use]
    pub fn current(self, now: f64) -> Self {
        let fresh = now - self.at < LIMITS_STALE_MS;
        let open = |window: &Limit| fresh && window.resets_at > now / 1000.0;

        Self {
            at: self.at,
            five_hour: self.five_hour.filter(open),
            weekly: self.weekly.filter(open),
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::{Limit, Limits};

    const NOW: f64 = 100_000_000.0;

    #[test]
    fn only_the_windows_of_a_fresh_reading_that_have_not_reset_hold() {
        let six_hours = 6.0 * 3_600_000.0;
        let cases = [
            ("fresh", NOW - 1.0, 100_001.0, true),
            (
                "just inside six hours",
                NOW - six_hours + 1.0,
                100_001.0,
                true,
            ),
            ("six hours old", NOW - six_hours, 100_001.0, false),
            ("reset this second", NOW, 100_000.0, false),
        ];

        for (name, at, resets_at, holds) in cases {
            let window = Limit {
                pct: 10.0,
                resets_at,
            };
            let got = Limits {
                at,
                five_hour: Some(window),
                weekly: Some(window),
            }
            .current(NOW);

            assert_eq!(got.five_hour.is_some(), holds, "{name}");
            assert_eq!(got.weekly.is_some(), holds, "{name}");
        }
    }

    #[test]
    fn a_window_that_does_not_read_is_left_out() {
        let got = Limits::from_value(&json!({
            "at": 5,
            "fiveHour": {"pct": "10", "resetsAt": 9},
            "weekly": {"pct": 42.5, "resetsAt": 9},
        }))
        .and_then(|limits| limits.weekly.map(|weekly| (limits.five_hour, weekly)));

        assert_eq!(
            got.map(|(five, weekly)| (five, weekly.percent(), weekly.resets_at_ms())),
            Some((None, 43, 9000))
        );
        assert_eq!(Limits::from_value(&json!([1])), None);
    }
}
