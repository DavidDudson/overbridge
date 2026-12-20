//! Claude's usage limits at the foot of the sidebar (`src/limits.ts`).

use ob_history::series::window_secs;
use ob_termtext::{Color, colorize, dim, fit};
use serde::Deserialize;
use serde_json::Value;

use crate::num::whole;

/// The five-hour window.
const FIVE_HOUR_SECS: f64 = 5.0 * 3600.0;
/// The weekly window.
const WEEK_SECS: f64 = 7.0 * 86_400.0;
/// Limits last written longer ago than this are shown as unknown.
const LIMITS_STALE_MS: f64 = 6.0 * 3_600_000.0;
const HOURGLASS: &str = "\u{f051f}";
const CALENDAR: &str = "\u{f00ed}";
const SECS_PER_MIN: u64 = 60;
const SECS_PER_HOUR: u64 = 3600;
const SECS_PER_DAY: u64 = 86_400;
/// Usage, in percent, from which a limit is red whatever its projection.
const RED_PCT: f64 = 90.0;
/// Projected usage, in percent, from which a limit is red.
const RED_PROJECTED: f64 = 100.0;
/// Projected usage, in percent, from which a limit is yellow.
const YELLOW_PROJECTED: f64 = 75.0;
/// A window needs this share (1 in 10) elapsed before its projection is worth more than the raw usage.
const MIN_ELAPSED_SHARE: f64 = 10.0;

/// One window: how much is used and when it resets (epoch seconds).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    pub pct: f64,
    pub resets_at: f64,
}

/// What Claude's statusline wrote: when, and the two windows.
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

/// The working hours the weekly window is counted in (the root config's object) and the local zone they are read in.
#[derive(Debug, Clone, Copy)]
pub struct Hours<'a> {
    pub working: Option<&'a Value>,
    /// Minutes the local zone is east of UTC.
    pub offset_min: f64,
}

/// `2h10m` or `3d4h`.
fn time_left(secs: f64) -> String {
    let total = whole(secs);

    if total >= SECS_PER_DAY {
        format!(
            "{}d{}h",
            total / SECS_PER_DAY,
            total % SECS_PER_DAY / SECS_PER_HOUR
        )
    } else {
        working_time(total)
    }
}

fn working_time(total: u64) -> String {
    format!(
        "{}h{}m",
        total / SECS_PER_HOUR,
        total % SECS_PER_HOUR / SECS_PER_MIN
    )
}

/// One row's window: its name, size and whether it is counted in working time.
#[derive(Clone, Copy)]
struct Window<'a> {
    icon: &'static str,
    name: &'static str,
    secs: f64,
    hours: Option<Hours<'a>>,
}

impl Window<'_> {
    fn progress(&self, limit: Limit, now_secs: f64) -> (f64, f64) {
        let (working, offset_min) = self
            .hours
            .map_or((None, 0.0), |hours| (hours.working, hours.offset_min));

        window_secs(limit.resets_at, self.secs, now_secs, working, offset_min)
    }

    fn left_text(&self, limit: Limit, now_secs: f64) -> String {
        match self.hours.and_then(|hours| hours.working) {
            Some(_) => working_time(whole(self.progress(limit, now_secs).1)),
            None => time_left(limit.resets_at - now_secs),
        }
    }

    /// Green below 75% projected usage at reset, yellow below 100%, red at or above (or 90% used). Early in a window (under 10% elapsed) the projection is noise, so raw usage stands in.
    fn color(&self, limit: Limit, now_secs: f64) -> Color {
        let (elapsed, left) = self.progress(limit, now_secs);
        let total = elapsed + left;
        let projected = if elapsed > 0.0 && elapsed * MIN_ELAPSED_SHARE >= total {
            limit.pct * total / elapsed
        } else {
            limit.pct
        };

        if limit.pct >= RED_PCT || projected >= RED_PROJECTED {
            Color::Red
        } else if projected >= YELLOW_PROJECTED {
            Color::Yellow
        } else {
            Color::Green
        }
    }

    fn row(&self, limit: Option<Limit>, now_secs: f64, width: usize) -> String {
        let Some(found) = limit.filter(|window| window.resets_at > now_secs) else {
            return dim(&fit(&format!("{} {} –", self.icon, self.name), width));
        };
        let text = fit(
            &format!(
                "{} {} {}% {}",
                self.icon,
                self.name,
                found.pct,
                self.left_text(found, now_secs)
            ),
            width,
        );

        colorize(&text, self.color(found, now_secs))
    }
}

/// The two limit rows, each fitted to `width`; `now` is epoch milliseconds. The five-hour window always keeps wall time: it opens at the first message, so it falls inside use.
#[must_use]
pub fn limit_rows(
    limits: Option<&Limits>,
    width: usize,
    now: f64,
    hours: Hours<'_>,
) -> Vec<String> {
    let fresh = limits.filter(|found| now - found.at < LIMITS_STALE_MS);
    let secs = now / 1000.0;
    let five = Window {
        icon: HOURGLASS,
        name: "Hourly",
        secs: FIVE_HOUR_SECS,
        hours: None,
    };
    let week = Window {
        icon: CALENDAR,
        name: "Weekly",
        secs: WEEK_SECS,
        hours: Some(hours),
    };

    vec![
        five.row(fresh.and_then(|found| found.five_hour), secs, width),
        week.row(fresh.and_then(|found| found.weekly), secs, width),
    ]
}
