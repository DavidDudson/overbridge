//! One shared frame for the moving state glyphs. It ticks only while one is drawn in a visible window.

use std::time::Duration;

use gpui::{App, Global, Window};
use ob_gui_api::metrics::motion::GLYPH_FRAME_MS;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Motion {
    enabled: bool,
    frame: usize,
    painted: bool,
    ticking: bool,
}

impl Global for Motion {}

impl Motion {
    /// A moving glyph is being drawn. True when the tick has to start.
    const fn paint(&mut self, visible: bool) -> bool {
        if !(self.enabled && visible) {
            return false;
        }
        self.painted = true;
        !std::mem::replace(&mut self.ticking, true)
    }

    /// False ends the tick: nothing moving was drawn since the last one.
    fn step(&mut self) -> bool {
        if std::mem::take(&mut self.painted) {
            self.frame = self.frame.wrapping_add(1);
        } else {
            self.ticking = false;
        }
        self.ticking
    }
}

/// Off, every glyph holds its first frame.
pub(crate) fn configure(enabled: bool, window: &Window, cx: &mut App) {
    cx.default_global::<Motion>().enabled = enabled;
    // A hidden window draws nothing, so the tick has ended: draw once to start it again.
    window
        .observe_window_visibility(|visibility, window, _| {
            if visibility.is_visible() {
                window.refresh();
            }
        })
        .detach();
}

/// The frame a moving glyph draws now.
pub(crate) fn frame(window: &Window, cx: &mut App) -> usize {
    let visible = window.visibility().is_visible();
    let motion = cx.default_global::<Motion>();
    let start = motion.paint(visible);
    let frame = motion.frame;
    if start {
        cx.spawn(async move |cx| {
            let wait = Duration::from_millis(u64::from(GLYPH_FRAME_MS));
            let mut going = true;
            while going {
                cx.background_executor().timer(wait).await;
                going = cx.update(tick);
            }
        })
        .detach();
    }
    frame
}

fn tick(cx: &mut App) -> bool {
    let going = cx.default_global::<Motion>().step();
    if going {
        cx.refresh_windows();
    }
    going
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn on() -> Motion {
        Motion {
            enabled: true,
            ..Motion::default()
        }
    }

    #[test]
    fn the_tick_starts_once_and_ends_when_nothing_moving_is_drawn() {
        let mut motion = on();

        assert_eq!([motion.paint(true), motion.paint(true)], [true, false]);
        assert_eq!((motion.step(), motion.frame), (true, 1));
        assert_eq!((motion.step(), motion.frame), (false, 1));
        assert!(motion.paint(true), "a later draw starts it again");
    }

    #[test]
    fn a_hidden_window_or_the_setting_off_starts_nothing() {
        let cases = [(on(), false), (Motion::default(), true)];
        let started = cases.map(|(mut motion, visible)| motion.paint(visible));

        assert_eq!(started, [false, false]);
    }
}
