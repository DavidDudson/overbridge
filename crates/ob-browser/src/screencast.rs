//! When the browser is streamed and how fast: the controller that keeps the screencast's CPU cost near zero.
//!
//! Chromium produces a frame only when the page changes, and sends the next one only after the last is acknowledged.
//! The controller adds three things on top: nothing is streamed unless the pane is visible and focused, the stream
//! slows to an idle rate once the user has not touched it for a while, and acknowledgements are paced so a busy page
//! cannot run past the rate cap. It is pure: events and a clock in, [`CastCommand`]s out.

/// Chromium renders at the display's rate; `everyNthFrame` divides it.
const DISPLAY_HZ: u32 = 60;

/// The tunables, all with defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreencastConfig {
    /// Frames per second while the user is working in the panel.
    pub active_fps: u32,
    /// Frames per second once the user has been idle for `idle_after_ms`.
    pub idle_fps: u32,
    pub idle_after_ms: u64,
    /// JPEG quality, 0 to 100.
    pub quality: u8,
    pub max_width: u32,
    pub max_height: u32,
}

impl Default for ScreencastConfig {
    fn default() -> Self {
        Self {
            active_fps: 10,
            idle_fps: 2,
            idle_after_ms: 3_000,
            quality: 70,
            max_width: 1920,
            max_height: 1080,
        }
    }
}

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastEvent {
    /// The pane is shown or hidden.
    Visible(bool),
    /// The pane has or lost keyboard focus.
    Focus(bool),
    /// The user clicked, typed or scrolled in the panel.
    Input,
    /// Chromium sent a frame (`Page.screencastFrame`) with this session id.
    Frame { session_id: i64 },
    /// Time passed.
    Tick,
}

/// What to do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastCommand {
    /// `Page.startScreencast`.
    Start {
        every_nth_frame: u32,
        quality: u8,
        max_width: u32,
        max_height: u32,
    },
    /// `Page.stopScreencast`.
    Stop,
    /// `Page.screencastFrameAck`.
    Ack { session_id: i64 },
    /// Decode the frame just received and show it.
    Paint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rate {
    Active,
    Idle,
}

/// The screencast of one browser.
#[derive(Clone, Debug)]
pub struct Screencast {
    config: ScreencastConfig,
    visible: bool,
    focused: bool,
    running: Option<Rate>,
    last_input_ms: u64,
    last_ack_ms: Option<u64>,
    held: Vec<i64>,
}

fn fps_of(config: &ScreencastConfig, rate: Rate) -> u32 {
    match rate {
        Rate::Active => config.active_fps,
        Rate::Idle => config.idle_fps,
    }
    .max(1)
}

impl Screencast {
    #[must_use]
    pub const fn new(config: ScreencastConfig) -> Self {
        Self {
            config,
            visible: false,
            focused: false,
            running: None,
            last_input_ms: 0,
            last_ack_ms: None,
            held: Vec::new(),
        }
    }

    /// Whether Chromium is being asked for frames.
    #[must_use]
    pub const fn streaming(&self) -> bool {
        self.running.is_some()
    }

    /// Take one event at `now_ms`; the commands to send, in order.
    pub fn step(&mut self, event: CastEvent, now_ms: u64) -> Vec<CastCommand> {
        match event {
            CastEvent::Visible(shown) => self.visible = shown,
            CastEvent::Focus(has) => self.focused = has,
            CastEvent::Input => {
                if self.running.is_some() {
                    self.last_input_ms = now_ms;
                }
            }
            CastEvent::Frame { session_id } => return self.frame(session_id, now_ms),
            CastEvent::Tick => {}
        }

        let mut commands = self.reconcile(now_ms);

        commands.extend(self.release(now_ms));

        commands
    }

    const fn wanted(&self, now_ms: u64) -> Option<Rate> {
        if !(self.visible && self.focused) {
            None
        } else if self.running.is_none()
            || now_ms.saturating_sub(self.last_input_ms) < self.config.idle_after_ms
        {
            Some(Rate::Active)
        } else {
            Some(Rate::Idle)
        }
    }

    fn reconcile(&mut self, now_ms: u64) -> Vec<CastCommand> {
        let want = self.wanted(now_ms);
        let mut commands = Vec::new();

        if want == self.running {
            return commands;
        }

        if self.running.is_some() {
            commands.push(CastCommand::Stop);
            self.held.clear();
        } else {
            self.last_input_ms = now_ms;
        }

        if let Some(rate) = want {
            commands.push(CastCommand::Start {
                every_nth_frame: DISPLAY_HZ.div_ceil(fps_of(&self.config, rate)),
                quality: self.config.quality,
                max_width: self.config.max_width,
                max_height: self.config.max_height,
            });
        }

        self.running = want;

        commands
    }

    fn due(&self, now_ms: u64) -> bool {
        let Some(rate) = self.running else {
            return false;
        };
        let interval = 1_000_u64
            .checked_div(u64::from(fps_of(&self.config, rate)))
            .unwrap_or(0);

        self.last_ack_ms
            .is_none_or(|last| now_ms.saturating_sub(last) >= interval)
    }

    fn frame(&mut self, session_id: i64, now_ms: u64) -> Vec<CastCommand> {
        if self.running.is_none() {
            return Vec::new();
        }

        self.held.push(session_id);

        let mut commands = vec![CastCommand::Paint];

        commands.extend(self.release(now_ms));

        commands
    }

    /// One ack per interval, oldest first, so a busy page cannot run past the cap.
    fn release(&mut self, now_ms: u64) -> Option<CastCommand> {
        if self.held.is_empty() || !self.due(now_ms) {
            return None;
        }

        let session_id = self.held.remove(0);

        self.last_ack_ms = Some(now_ms);

        Some(CastCommand::Ack { session_id })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    const ACTIVE_START: CastCommand = CastCommand::Start {
        every_nth_frame: 6,
        quality: 70,
        max_width: 1920,
        max_height: 1080,
    };
    const IDLE_START: CastCommand = CastCommand::Start {
        every_nth_frame: 30,
        quality: 70,
        max_width: 1920,
        max_height: 1080,
    };

    fn shown() -> Screencast {
        let mut cast = Screencast::new(ScreencastConfig::default());

        cast.step(CastEvent::Visible(true), 1_000);
        cast.step(CastEvent::Focus(true), 1_000);

        cast
    }

    #[test]
    fn nothing_streams_until_the_pane_is_visible_and_focused() {
        let mut cast = Screencast::new(ScreencastConfig::default());

        assert_eq!(cast.step(CastEvent::Visible(true), 1_000), []);
        assert_eq!(cast.streaming(), false);
        assert_eq!(cast.step(CastEvent::Focus(true), 1_001), [ACTIVE_START]);
        assert_eq!(cast.streaming(), true);
    }

    #[test]
    fn hiding_or_losing_focus_stops_the_stream_at_once() {
        let mut cast = shown();

        assert_eq!(
            cast.step(CastEvent::Visible(false), 2_000),
            [CastCommand::Stop]
        );
        assert_eq!(cast.step(CastEvent::Visible(true), 2_100), [ACTIVE_START]);
        assert_eq!(
            cast.step(CastEvent::Focus(false), 2_200),
            [CastCommand::Stop]
        );
        assert_eq!(cast.step(CastEvent::Tick, 9_000), []);
    }

    #[test]
    fn a_frame_while_stopped_is_dropped_without_an_ack() {
        let mut cast = Screencast::new(ScreencastConfig::default());

        assert_eq!(cast.step(CastEvent::Frame { session_id: 1 }, 0), []);
    }

    #[test]
    fn frames_are_acked_no_faster_than_the_rate_cap() {
        let mut cast = shown();

        assert_eq!(
            cast.step(CastEvent::Frame { session_id: 1 }, 1_010),
            [CastCommand::Paint, CastCommand::Ack { session_id: 1 }]
        );
        // 40 ms later: under the 100 ms interval of 10 fps, so the ack is held
        assert_eq!(
            cast.step(CastEvent::Frame { session_id: 2 }, 1_050),
            [CastCommand::Paint]
        );
        assert_eq!(cast.step(CastEvent::Tick, 1_090), []);
        assert_eq!(
            cast.step(CastEvent::Tick, 1_110),
            [CastCommand::Ack { session_id: 2 }]
        );
    }

    #[test]
    fn a_user_idle_for_the_grace_slows_the_stream_and_input_speeds_it_up() {
        let mut cast = shown();

        assert_eq!(cast.step(CastEvent::Tick, 3_999), []);
        assert_eq!(
            cast.step(CastEvent::Tick, 4_000),
            [CastCommand::Stop, IDLE_START]
        );
        assert_eq!(
            cast.step(CastEvent::Input, 5_000),
            [CastCommand::Stop, ACTIVE_START]
        );
        assert_eq!(cast.step(CastEvent::Tick, 7_999), []);
    }

    #[test]
    fn a_burst_of_frames_is_acked_one_per_interval_oldest_first() {
        let mut cast = shown();

        assert_eq!(
            cast.step(CastEvent::Frame { session_id: 1 }, 1_010),
            [CastCommand::Paint, CastCommand::Ack { session_id: 1 }]
        );
        assert_eq!(
            cast.step(CastEvent::Frame { session_id: 2 }, 1_020),
            [CastCommand::Paint]
        );
        assert_eq!(
            cast.step(CastEvent::Frame { session_id: 3 }, 1_030),
            [CastCommand::Paint]
        );
        assert_eq!(
            cast.step(CastEvent::Tick, 1_110),
            [CastCommand::Ack { session_id: 2 }]
        );
        assert_eq!(cast.step(CastEvent::Tick, 1_150), []);
        assert_eq!(
            cast.step(CastEvent::Tick, 1_210),
            [CastCommand::Ack { session_id: 3 }]
        );
    }

    #[test]
    fn a_held_ack_is_dropped_when_the_stream_stops() {
        let mut cast = shown();

        cast.step(CastEvent::Frame { session_id: 1 }, 1_010);
        cast.step(CastEvent::Frame { session_id: 2 }, 1_020);
        cast.step(CastEvent::Visible(false), 1_030);

        assert_eq!(cast.step(CastEvent::Tick, 2_000), []);
    }
}
