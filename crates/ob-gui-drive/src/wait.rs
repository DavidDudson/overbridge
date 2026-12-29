//! Waiting for the window to redraw, read from the `frame` lines it logs.

use std::time::Duration;

/// How long the window must draw nothing to count as done with a step.
pub(crate) const QUIET: Duration = Duration::from_millis(150);
/// The least a step that moves the pointer takes: longer than the delay before the window opens a hover popover. A longer quiet
/// would not do, since a focused text field redraws each time its cursor blinks.
pub(crate) const HOVER_DWELL: Duration = Duration::from_millis(700);
/// How long one step may take before the run fails.
pub(crate) const LIMIT: Duration = Duration::from_secs(10);
const TICK: Duration = Duration::from_millis(10);

/// What the window logs, and the passing of time.
pub(crate) trait Watch {
    fn frames(&mut self) -> Result<u64, String>;
    /// The `state` lines of the last whole frame, without the prefix.
    fn state(&mut self) -> Result<Vec<String>, String>;
    fn pause(&mut self, time: Duration);
}

/// The `state` lines written before the last `frame` line of `log`, so never half a frame's.
pub(crate) fn last_state(log: &str) -> Vec<String> {
    let lines: Vec<&str> = log.lines().collect();
    let Some(end) = lines.iter().rposition(|line| *line == "frame") else {
        return Vec::new();
    };
    let before = lines.get(..end).unwrap_or_default();
    let start = before
        .iter()
        .rposition(|line| *line == "frame")
        .map_or(0, |at| at.saturating_add(1));

    before
        .iter()
        .skip(start)
        .filter_map(|line| line.strip_prefix("state "))
        .map(str::to_owned)
        .collect()
}

/// Returns once a `state` line contains `want`, else names what the window last drew.
pub(crate) fn expect(watch: &mut impl Watch, want: &str) -> Result<(), String> {
    let mut spent = Duration::ZERO;
    loop {
        let drawn = watch.state()?;
        if drawn.iter().any(|line| line.contains(want)) {
            return Ok(());
        }
        if spent >= LIMIT {
            return Err(format!(
                "not drawn within {}s; the window drew:\n  {}",
                LIMIT.as_secs(),
                drawn.join("\n  ")
            ));
        }
        watch.pause(TICK);
        spent = spent.saturating_add(TICK);
    }
}

/// Returns once at least `dwell` has passed and the window has stopped drawing. With `redraw`, it must first have drawn since `before`.
pub(crate) fn settle(
    watch: &mut impl Watch,
    before: u64,
    redraw: bool,
    dwell: Duration,
) -> Result<(), String> {
    let mut seen = before;
    let mut quiet = Duration::ZERO;
    let mut spent = Duration::ZERO;
    while spent < LIMIT {
        watch.pause(TICK);
        spent = spent.saturating_add(TICK);
        let now = watch.frames()?;
        quiet = if now == seen {
            quiet.saturating_add(TICK)
        } else {
            Duration::ZERO
        };
        seen = now;
        if spent >= dwell && quiet >= QUIET && (!redraw || seen > before) {
            return Ok(());
        }
    }
    let failed = if seen > before {
        "was still drawing after"
    } else {
        "did not redraw within"
    };
    Err(format!("the window {failed} {}s", LIMIT.as_secs()))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// Draws a frame on every tick up to `draws_until`.
    struct Fake {
        tick: u64,
        draws_until: u64,
        frames: u64,
    }

    impl Watch for Fake {
        fn frames(&mut self) -> Result<u64, String> {
            Ok(self.frames)
        }

        fn state(&mut self) -> Result<Vec<String>, String> {
            Ok(last_state(if self.tick < self.draws_until {
                "state screen work\nframe\n"
            } else {
                "state screen work\nframe\nstate screen fleet\nframe\nstate screen perf\n"
            }))
        }

        fn pause(&mut self, _: Duration) {
            self.tick = self.tick.saturating_add(1);
            if self.tick <= self.draws_until {
                self.frames = self.frames.saturating_add(1);
            }
        }
    }

    #[test]
    fn an_expected_line_is_waited_for_in_whole_frames_only() {
        let cases = [
            ("screen fleet", Ok(())),
            (
                "screen perf",
                Err("not drawn within 10s; the window drew:\n  screen fleet".into()),
            ),
        ];
        for (want, result) in cases {
            let mut fake = Fake {
                tick: 0,
                draws_until: 5,
                frames: 0,
            };
            assert_eq!(expect(&mut fake, want), result);
        }
    }

    #[test]
    fn a_step_ends_once_the_window_is_quiet_or_fails_at_the_limit() {
        let cases = [
            (0, false, Duration::ZERO, Ok(()), 15),
            (0, false, HOVER_DWELL, Ok(()), 70),
            (3, true, Duration::ZERO, Ok(()), 18),
            (
                0,
                true,
                Duration::ZERO,
                Err("the window did not redraw within 10s".into()),
                1000,
            ),
            (
                u64::MAX,
                true,
                Duration::ZERO,
                Err("the window was still drawing after 10s".into()),
                1000,
            ),
        ];
        for (draws_until, redraw, dwell, want, ticks) in cases {
            let mut fake = Fake {
                tick: 0,
                draws_until,
                frames: 0,
            };
            assert_eq!(settle(&mut fake, 0, redraw, dwell), want);
            assert_eq!(fake.tick, ticks);
        }
    }
}
