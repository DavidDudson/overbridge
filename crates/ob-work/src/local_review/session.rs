//! The loop of the pane over a terminal: draw, wait for a key, run what it asked for, reload on a timer.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use ob_termtext::{Chunk, Paste};

use super::pane::{Host, Pane};
use crate::tty::Terminal;
use crate::tty::input::{Input, decode};
use crate::tty::style::clip_ansi;

/// How often the list reads `state.json` again.
const REFRESH: Duration = Duration::from_secs(2);

/// How long a half-read paste marker waits for its rest before it counts as typed.
const MARKER_WAIT: Duration = Duration::from_millis(100);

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

fn keys(bytes: &[u8]) -> Vec<Input> {
    decode(&String::from_utf8_lossy(bytes))
}

/// The inputs of one read, each paste whole; once `expired`, an empty read releases a half-read paste marker.
fn read_inputs(paste: Paste, bytes: &[u8], expired: bool) -> (Vec<Input>, Paste) {
    if bytes.is_empty() && expired {
        let (typed, next) = paste.idle();

        return (keys(&typed), next);
    }

    let (chunks, next) = paste.feed(bytes);
    let inputs = chunks
        .into_iter()
        .flat_map(|chunk| match chunk {
            Chunk::Keys(typed) => keys(&typed),
            Chunk::Paste(pasted) => vec![Input::Paste(pasted)],
        })
        .collect();

    (inputs, next)
}

/// Reads away what is waiting, keeping track of an open paste so its tail is never read as keys.
fn drain(mut paste: Paste, term: &mut dyn Terminal) -> Paste {
    while let Some(bytes) = term.read(Duration::ZERO).filter(|bytes| !bytes.is_empty()) {
        paste = paste.feed(&bytes).1;
    }

    paste.mute()
}

/// Run `pane` on `term` until the list is quit or the input ends.
pub(super) fn run<H: Host>(pane: &mut Pane<H>, term: &mut dyn Terminal) {
    let mut last = String::new();
    let mut loaded = Instant::now();
    let mut paste = Paste::default();
    let mut marker_due = Instant::now();

    pane.reload();
    draw(pane, term, &mut last);

    loop {
        let wait = if paste.holds_keys() {
            marker_due
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1))
        } else {
            REFRESH
        };
        let Some(bytes) = term.read(wait) else {
            return;
        };
        let (inputs, next) = read_inputs(paste, &bytes, Instant::now() >= marker_due);

        paste = next;
        if !bytes.is_empty() {
            marker_due = Instant::now()
                .checked_add(MARKER_WAIT)
                .unwrap_or_else(Instant::now);
        }
        for input in inputs {
            if pane.quits(&input) {
                return;
            }

            pane.input(&input);

            if pane.take_job_pending() {
                draw(pane, term, &mut last);
                pane.settle();
                // keys typed while it ran were for the screen before it
                paste = drain(paste, term);
            }
        }

        if loaded.elapsed() >= REFRESH {
            pane.reload();
            loaded = Instant::now();
        }

        draw(pane, term, &mut last);
    }
}
