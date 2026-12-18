use std::io::Write as _;
use std::time::Instant;

use gpui::{App, Context, IntoElement, Render, Window, div, rgb};
use gpui::{ParentElement as _, Styled as _};

use crate::options::Options;

const BACKGROUND: u32 = 0x002b_2b2b;
const FOREGROUND: u32 = 0x00a9_b7c6;

/// The root view of the window.
pub(crate) struct Shell {
    started: Instant,
    options: Options,
    reported: bool,
}

impl Shell {
    pub(crate) const fn new(started: Instant, options: Options) -> Self {
        Self {
            started,
            options,
            reported: false,
        }
    }
}

fn on_first_frame(options: Options, started: Instant, cx: &App) {
    if options.report_first_frame {
        writeln!(
            std::io::stderr(),
            "first_frame_ms={:.1}",
            started.elapsed().as_secs_f64() * 1000.0
        )
        .unwrap_or_default();
    }
    if options.exit_after_first_frame {
        cx.quit();
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<'_, Self>) -> impl IntoElement {
        if !self.reported {
            self.reported = true;
            let started = self.started;
            let options = self.options;
            window.on_next_frame(move |_, cx| on_first_frame(options, started, cx));
        }
        div()
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(FOREGROUND))
            .child("overbridge")
    }
}
