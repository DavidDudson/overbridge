//! The browser's lifecycle as a state machine over events and one effect per step.

use crate::config::{BrowserConfig, BrowserMode};

/// Milliseconds a launched browser may take to paint before it is given up on.
pub const LAUNCH_TIMEOUT_MS: u64 = 30_000;

/// Where the browser is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// No process.
    Closed,
    /// Launched at `since_ms`, not yet painted. `hide` is a Hide that arrived meanwhile.
    Starting { since_ms: u64, hide: bool },
    /// Shown over the diff slot.
    Visible,
    /// Alive but concealed since `since_ms`.
    Hidden { since_ms: u64 },
}

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The app answered its ready check.
    AppReady,
    /// The user or an agent asked for the browser.
    Open,
    /// The browser painted its first frame.
    Ready,
    Show,
    Hide,
    /// The app stopped, or the workspace is being removed.
    Close,
    /// The process is gone without being asked.
    Crashed,
    /// Time passed; the clock is the caller's.
    Tick,
}

/// What the caller must do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Launch,
    Reveal,
    Conceal,
    Terminate,
}

/// The lifecycle of one workspace's browser.
#[derive(Debug, Clone, Copy)]
pub struct Host {
    config: BrowserConfig,
    phase: Phase,
}

impl Host {
    #[must_use]
    pub const fn new(config: BrowserConfig) -> Self {
        Self {
            config,
            phase: Phase::Closed,
        }
    }

    #[must_use]
    pub const fn phase(&self) -> Phase {
        self.phase
    }

    /// Applies `event` at `now_ms` and returns the effect to run.
    pub fn step(&mut self, event: Event, now_ms: u64) -> Option<Effect> {
        let launching = Phase::Starting {
            since_ms: now_ms,
            hide: false,
        };
        let (phase, effect) = match (self.phase, event) {
            (Phase::Closed, Event::AppReady) if self.config.mode == BrowserMode::Auto => {
                (launching, Some(Effect::Launch))
            }
            (Phase::Closed, Event::Open) if self.config.mode != BrowserMode::Off => {
                (launching, Some(Effect::Launch))
            }
            (Phase::Starting { hide, .. }, Event::Ready) => {
                if hide {
                    (Phase::Hidden { since_ms: now_ms }, Some(Effect::Conceal))
                } else {
                    (Phase::Visible, Some(Effect::Reveal))
                }
            }
            (Phase::Starting { since_ms, .. }, Event::Hide) => (
                Phase::Starting {
                    since_ms,
                    hide: true,
                },
                None,
            ),
            (Phase::Starting { since_ms, .. }, Event::Show | Event::Open) => (
                Phase::Starting {
                    since_ms,
                    hide: false,
                },
                None,
            ),
            (Phase::Starting { since_ms, .. }, Event::Tick)
                if now_ms.saturating_sub(since_ms) >= LAUNCH_TIMEOUT_MS =>
            {
                (Phase::Closed, Some(Effect::Terminate))
            }
            (Phase::Visible, Event::Hide) => {
                (Phase::Hidden { since_ms: now_ms }, Some(Effect::Conceal))
            }
            (Phase::Hidden { .. }, Event::Show | Event::Open) => {
                (Phase::Visible, Some(Effect::Reveal))
            }
            (Phase::Hidden { since_ms }, Event::Tick) if self.idle_expired(since_ms, now_ms) => {
                (Phase::Closed, Some(Effect::Terminate))
            }
            (Phase::Starting { .. } | Phase::Visible | Phase::Hidden { .. }, Event::Close) => {
                (Phase::Closed, Some(Effect::Terminate))
            }
            (Phase::Starting { .. } | Phase::Visible | Phase::Hidden { .. }, Event::Crashed) => {
                (Phase::Closed, None)
            }
            (phase, _) => (phase, None),
        };
        self.phase = phase;
        effect
    }

    fn idle_expired(&self, since_ms: u64, now_ms: u64) -> bool {
        let minutes = u64::from(self.config.idle_close_minutes);
        minutes != 0 && now_ms.saturating_sub(since_ms) >= minutes.saturating_mul(60_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(mode: BrowserMode, idle_close_minutes: u32) -> Host {
        Host::new(BrowserConfig {
            mode,
            idle_close_minutes,
            ..BrowserConfig::default()
        })
    }

    fn run(mut host: Host, steps: &[(Event, u64)]) -> (Phase, Vec<Option<Effect>>) {
        let effects = steps
            .iter()
            .map(|&(event, now_ms)| host.step(event, now_ms))
            .collect();
        (host.phase(), effects)
    }

    #[test]
    fn app_ready_opens_only_in_auto() {
        for (mode, phase, effect) in [
            (
                BrowserMode::Auto,
                Phase::Starting {
                    since_ms: 0,
                    hide: false,
                },
                Some(Effect::Launch),
            ),
            (BrowserMode::Manual, Phase::Closed, None),
            (BrowserMode::Off, Phase::Closed, None),
        ] {
            assert_eq!(
                run(host(mode, 10), &[(Event::AppReady, 0)]),
                (phase, vec![effect]),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn off_refuses_an_explicit_open() {
        assert_eq!(
            run(host(BrowserMode::Off, 10), &[(Event::Open, 0)]),
            (Phase::Closed, vec![None])
        );
        assert_eq!(
            run(host(BrowserMode::Manual, 10), &[(Event::Open, 0)]),
            (
                Phase::Starting {
                    since_ms: 0,
                    hide: false
                },
                vec![Some(Effect::Launch)]
            )
        );
    }

    #[test]
    fn a_hide_while_starting_lands_hidden() {
        let steps = [(Event::Open, 0), (Event::Hide, 5), (Event::Ready, 400)];
        let (phase, effects) = run(host(BrowserMode::Manual, 10), &steps);
        assert_eq!(phase, Phase::Hidden { since_ms: 400 });
        assert_eq!(
            effects,
            vec![Some(Effect::Launch), None, Some(Effect::Conceal)]
        );
    }

    #[test]
    fn a_browser_that_never_paints_is_terminated() {
        for (tick_ms, closed) in [(LAUNCH_TIMEOUT_MS - 1, false), (LAUNCH_TIMEOUT_MS, true)] {
            let (phase, effects) = run(
                host(BrowserMode::Manual, 10),
                &[(Event::Open, 0), (Event::Tick, tick_ms)],
            );
            assert_eq!(phase == Phase::Closed, closed, "{tick_ms}");
            assert_eq!(effects[1], closed.then_some(Effect::Terminate));
        }
    }

    #[test]
    fn app_ready_never_takes_the_slot_back_from_a_hidden_browser() {
        let steps = [
            (Event::Open, 0),
            (Event::Ready, 1),
            (Event::Hide, 2),
            (Event::AppReady, 3),
        ];
        for mode in [BrowserMode::Auto, BrowserMode::Manual] {
            assert_eq!(
                run(host(mode, 10), &steps).0,
                Phase::Hidden { since_ms: 2 },
                "{mode:?}"
            );
        }
    }

    #[test]
    fn show_and_hide_swap_without_relaunch() {
        let steps = [
            (Event::Open, 0),
            (Event::Ready, 100),
            (Event::Hide, 200),
            (Event::Show, 300),
        ];
        let (phase, effects) = run(host(BrowserMode::Manual, 10), &steps);
        assert_eq!(phase, Phase::Visible);
        assert_eq!(
            effects,
            vec![
                Some(Effect::Launch),
                Some(Effect::Reveal),
                Some(Effect::Conceal),
                Some(Effect::Reveal)
            ]
        );
    }

    #[test]
    fn hidden_closes_after_the_idle_minutes_and_only_then() {
        let hidden = [(Event::Open, 0), (Event::Ready, 0), (Event::Hide, 1_000)];
        for (minutes, tick_ms, closed) in [
            (10, 1_000 + 599_999, false),
            (10, 1_000 + 600_000, true),
            (0, 1_000 + 86_400_000, false),
        ] {
            let mut steps = hidden.to_vec();
            steps.push((Event::Tick, tick_ms));
            let (phase, effects) = run(host(BrowserMode::Manual, minutes), &steps);
            assert_eq!(phase == Phase::Closed, closed, "{minutes} min at {tick_ms}");
            assert_eq!(
                effects.last().copied().flatten(),
                closed.then_some(Effect::Terminate)
            );
        }
    }

    #[test]
    fn a_visible_browser_never_idles_out() {
        let steps = [
            (Event::Open, 0),
            (Event::Ready, 0),
            (Event::Tick, 99_000_000),
        ];
        assert_eq!(run(host(BrowserMode::Manual, 10), &steps).0, Phase::Visible);
    }

    #[test]
    fn close_terminates_from_every_live_phase_and_a_crash_does_not() {
        for upto in [1, 2, 3] {
            let setup = [(Event::Open, 0), (Event::Ready, 1), (Event::Hide, 2)];
            let mut steps = setup[..upto].to_vec();
            steps.push((Event::Close, 9));
            let (phase, effects) = run(host(BrowserMode::Manual, 10), &steps);
            assert_eq!(
                (phase, effects.last().copied().flatten()),
                (Phase::Closed, Some(Effect::Terminate))
            );
            steps.pop();
            steps.push((Event::Crashed, 9));
            let (phase, effects) = run(host(BrowserMode::Manual, 10), &steps);
            assert_eq!(
                (phase, effects.last().copied().flatten()),
                (Phase::Closed, None)
            );
        }
        assert_eq!(
            run(host(BrowserMode::Manual, 10), &[(Event::Close, 0)]),
            (Phase::Closed, vec![None])
        );
    }
}
