//! The loop of the pane over a terminal: draw, wait for a key, run what it asked for, reload on a timer.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use super::pane::{Host, Pane};
use crate::tty::Terminal;
use crate::tty::input::decode;
use crate::tty::style::clip_ansi;

/// How often the list reads `state.json` again.
const REFRESH: Duration = Duration::from_secs(2);

const ESC: char = '\u{1b}';

/// The screen as rows, each placed by cursor position and cleared to its end, so a shorter row leaves nothing behind.
fn frame(rows: &[String], height: usize, width: usize) -> String {
    let mut out = String::new();

    for line in 0..height {
        let row = rows.get(line).map_or("", String::as_str);

        if write!(
            out,
            "{ESC}[{};1H{}{ESC}[0m{ESC}[K",
            line.saturating_add(1),
            clip_ansi(row, width)
        )
        .is_err()
        {
            break;
        }
    }

    out
}

fn draw<H: Host>(pane: &mut Pane<H>, term: &mut dyn Terminal, last: &mut String) {
    let (width, height) = term.size();
    let painted = frame(&pane.lines(height, width), height, width);

    if painted != *last {
        term.write(&painted);
        *last = painted;
    }
}

/// Run `pane` on `term` until the list is quit or the input ends.
pub(super) fn run<H: Host>(pane: &mut Pane<H>, term: &mut dyn Terminal) {
    let mut last = String::new();
    let mut loaded = Instant::now();

    pane.reload();
    draw(pane, term, &mut last);

    loop {
        let Some(bytes) = term.read(REFRESH) else {
            return;
        };

        for input in decode(&String::from_utf8_lossy(&bytes)) {
            if pane.quits(&input) {
                return;
            }

            pane.input(&input);

            if pane.take_job_pending() {
                draw(pane, term, &mut last);
                pane.settle();
                // keys typed while it ran were for the screen before it
                drop(term.read(Duration::ZERO));
            }
        }

        if loaded.elapsed() >= REFRESH {
            pane.reload();
            loaded = Instant::now();
        }

        draw(pane, term, &mut last);
    }
}
