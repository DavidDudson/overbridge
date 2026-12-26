//! Claude's usage limits at the foot of the sidebar.

use ob_history::runout::{LimitSpan, Risk, outlook};
use ob_state::{Limit, Limits};
use ob_termtext::{Color, colorize, dim, fit};
use serde_json::Value;

use crate::num::whole;

const HOURGLASS: &str = "\u{f051f}";
const CALENDAR: &str = "\u{f00ed}";
const SECS_PER_MIN: u64 = 60;
const SECS_PER_HOUR: u64 = 3600;
const SECS_PER_DAY: u64 = 86_400;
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

/// One row's window: its name, span and whether it is counted in working time.
#[derive(Clone, Copy)]
struct Window<'a> {
    icon: &'static str,
    name: &'static str,
    span: LimitSpan,
    hours: Option<Hours<'a>>,
}

impl Window<'_> {
    fn progress(&self, limit: Limit, now_secs: f64) -> (f64, f64) {
        let (working, offset_min) = self
            .hours
            .map_or((None, 0.0), |hours| (hours.working, hours.offset_min));

        self.span
            .progress(limit.resets_at, now_secs, working, offset_min)
    }

    fn left_text(&self, limit: Limit, now_secs: f64) -> String {
        match self.hours.and_then(|hours| hours.working) {
            Some(_) => working_time(whole(self.progress(limit, now_secs).1)),
            None => time_left(limit.resets_at - now_secs),
        }
    }

    /// Green, yellow or red by [`outlook`].
    fn color(&self, limit: Limit, now_secs: f64) -> Color {
        match outlook(limit.pct, self.progress(limit, now_secs)).risk {
            Risk::Low => Color::Green,
            Risk::Medium => Color::Yellow,
            Risk::High => Color::Red,
        }
    }

    fn row(&self, limit: Option<Limit>, now_secs: f64, width: usize) -> String {
        let Some(found) = limit else {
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

/// `now` is epoch ms.
#[must_use]
pub fn limit_rows(
    limits: Option<&Limits>,
    width: usize,
    now: f64,
    hours: Hours<'_>,
) -> Vec<String> {
    let current = limits.map(|found| found.current(now));
    let secs = now / 1000.0;
    let five = Window {
        icon: HOURGLASS,
        name: "5-hour",
        span: LimitSpan::FiveHour,
        hours: None,
    };
    let week = Window {
        icon: CALENDAR,
        name: "Weekly",
        span: LimitSpan::Weekly,
        hours: Some(hours),
    };

    vec![
        five.row(current.and_then(|found| found.five_hour), secs, width),
        week.row(current.and_then(|found| found.weekly), secs, width),
    ]
}
