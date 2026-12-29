//! Waiting for the window to redraw, read from the `frame` lines it logs.

use std::time::Duration;

/// How long the window must draw nothing to count as done with a step.
pub(crate) const QUIET: Duration = Duration::from_millis(150);
/// The quiet after the pointer travels: longer than the delay before the window opens a hover popover.
pub(crate) const HOVER_QUIET: Duration = Duration::from_millis(700);
/// How long one step may take before the run fails.
pub(crate) const LIMIT: Duration = Duration::from_secs(10);
const TICK: Duration = Duration::from_millis(10);

/// The window's frame count and the passing of time.
pub(crate) trait Watch {
    fn frames(&mut self) -> Result<u64, String>;
    fn pause(&mut self, time: Duration);
}

/// Returns once the window has drawn nothing for `wanted`. With `redraw`, it must first have drawn since `before`.
pub(crate) fn settle(
    watch: &mut impl Watch,
    before: u64,
    redraw: bool,
    wanted: Duration,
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
        if quiet >= wanted && (!redraw || seen > before) {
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

        fn pause(&mut self, _: Duration) {
            self.tick = self.tick.saturating_add(1);
            if self.tick <= self.draws_until {
                self.frames = self.frames.saturating_add(1);
            }
        }
    }

    #[test]
    fn a_step_ends_once_the_window_is_quiet_or_fails_at_the_limit() {
        let cases = [
            (0, false, QUIET, Ok(()), 15),
            (0, false, HOVER_QUIET, Ok(()), 70),
            (3, true, QUIET, Ok(()), 18),
            (
                0,
                true,
                QUIET,
                Err("the window did not redraw within 10s".into()),
                1000,
            ),
            (
                u64::MAX,
                true,
                QUIET,
                Err("the window was still drawing after 10s".into()),
                1000,
            ),
        ];
        for (draws_until, redraw, quiet, want, ticks) in cases {
            let mut fake = Fake {
                tick: 0,
                draws_until,
                frames: 0,
            };
            assert_eq!(settle(&mut fake, 0, redraw, quiet), want);
            assert_eq!(fake.tick, ticks);
        }
    }
}
