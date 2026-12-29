//! When the browser is streamed and how fast, keeping the screencast's CPU cost near zero.
//!
//! Chromium sends a frame only when the page changes, and the next only after the last is acknowledged. Nothing streams unless the pane is visible,
//! and acks are paced so a busy page cannot run past the rate cap, a lower one once the user stops touching it. Chromium's `everyNthFrame` is
//! left at every frame: it would skip the only frame a still page or a single click draws. Pure.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreencastConfig {
    pub active_fps: u32,
    pub idle_fps: u32,
    pub idle_after_ms: u64,
    /// 0 to 100.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastEvent {
    Visible(bool),
    /// A click, key, wheel or the pane taking the keyboard.
    Input,
    /// `Page.screencastFrame` with this session id.
    Frame {
        session_id: i64,
    },
    Tick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastCommand {
    /// `Page.startScreencast`.
    Start {
        quality: u8,
        max_width: u32,
        max_height: u32,
    },
    /// `Page.stopScreencast`.
    Stop,
    /// `Page.screencastFrameAck`.
    Ack {
        session_id: i64,
    },
    Paint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rate {
    Active,
    Idle,
}

#[derive(Clone, Debug)]
pub struct Screencast {
    config: ScreencastConfig,
    visible: bool,
    running: bool,
    last_input_ms: u64,
    last_ack_ms: Option<u64>,
    held: Vec<i64>,
}

impl Screencast {
    #[must_use]
    pub const fn new(config: ScreencastConfig) -> Self {
        Self {
            config,
            visible: false,
            running: false,
            last_input_ms: 0,
            last_ack_ms: None,
            held: Vec::new(),
        }
    }

    #[must_use]
    pub const fn streaming(&self) -> bool {
        self.running
    }

    pub fn step(&mut self, event: CastEvent, now_ms: u64) -> Vec<CastCommand> {
        match event {
            CastEvent::Visible(shown) => self.visible = shown,
            CastEvent::Input => {
                if self.running {
                    self.last_input_ms = now_ms;
                }
            }
            CastEvent::Frame { session_id } => return self.frame(session_id, now_ms),
            CastEvent::Tick => {}
        }

        let mut commands: Vec<_> = self.reconcile(now_ms).into_iter().collect();

        commands.extend(self.release(now_ms));

        commands
    }

    const fn rate(&self, now_ms: u64) -> Rate {
        if now_ms.saturating_sub(self.last_input_ms) < self.config.idle_after_ms {
            Rate::Active
        } else {
            Rate::Idle
        }
    }

    fn reconcile(&mut self, now_ms: u64) -> Option<CastCommand> {
        if self.visible == self.running {
            return None;
        }

        self.running = self.visible;

        if !self.running {
            self.held.clear();

            return Some(CastCommand::Stop);
        }

        self.last_input_ms = now_ms;

        Some(CastCommand::Start {
            quality: self.config.quality,
            max_width: self.config.max_width,
            max_height: self.config.max_height,
        })
    }

    fn due(&self, now_ms: u64) -> bool {
        let fps = match self.rate(now_ms) {
            Rate::Active => self.config.active_fps,
            Rate::Idle => self.config.idle_fps,
        };
        let interval = 1_000_u64.checked_div(u64::from(fps.max(1))).unwrap_or(0);

        self.running
            && self
                .last_ack_ms
                .is_none_or(|last| now_ms.saturating_sub(last) >= interval)
    }

    fn frame(&mut self, session_id: i64, now_ms: u64) -> Vec<CastCommand> {
        if !self.running {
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

    const START: CastCommand = CastCommand::Start {
        quality: 70,
        max_width: 1920,
        max_height: 1080,
    };

    fn shown() -> Screencast {
        let mut cast = Screencast::new(ScreencastConfig::default());

        cast.step(CastEvent::Visible(true), 1_000);

        cast
    }

    #[test]
    fn nothing_streams_until_the_pane_is_visible() {
        let mut cast = Screencast::new(ScreencastConfig::default());

        assert_eq!(cast.step(CastEvent::Tick, 1_000), []);
        assert_eq!(cast.streaming(), false);
        assert_eq!(cast.step(CastEvent::Visible(true), 1_001), [START]);
        assert_eq!(cast.streaming(), true);
    }

    #[test]
    fn hiding_stops_the_stream_at_once() {
        let mut cast = shown();

        assert_eq!(
            cast.step(CastEvent::Visible(false), 2_000),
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
    fn a_user_idle_for_the_grace_slows_the_acks_and_input_speeds_them_up() {
        let mut cast = shown();
        cast.step(CastEvent::Frame { session_id: 1 }, 4_000);
        cast.step(CastEvent::Frame { session_id: 2 }, 4_000);

        // idle since 1 000: 2 fps holds the ack for 500 ms, and the stream is not restarted
        assert_eq!(cast.step(CastEvent::Tick, 4_200), []);
        assert_eq!(
            cast.step(CastEvent::Input, 4_200),
            [CastCommand::Ack { session_id: 2 }]
        );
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
