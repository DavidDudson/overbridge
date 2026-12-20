//! The terminal loop every pane runs: raw mode, the alternate screen, input and a repaint when the frame changed.

use std::io::{self, Write as _};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::read;
use rustix::stdio::{stdin, stdout};
use rustix::termios::{
    OptionalActions, QueueSelector, Termios, tcflush, tcgetattr, tcgetwinsize, tcsetattr,
};

use crate::input::{Input, decode};
use crate::screen::{ENTER_SCREEN, LEAVE_SCREEN, frame};

/// The terminal's size in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub height: usize,
    pub width: usize,
}

/// What a pane wants after an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// Go on with the rest of the chunk.
    Stay,
    /// Drop the rest of the chunk: keys pasted after the one that armed a confirmation must not answer it.
    DropRest,
    /// Paint, then call [`Pane::work`]; keys typed meanwhile are dropped.
    Work,
    /// Close the pane.
    Quit,
}

/// A pane: what it draws, what a key does and what it reads on a timer.
pub trait Pane {
    /// The screen rows, styled, each at most `size.width` columns.
    fn render(&self, size: Size) -> Vec<String>;
    /// One input.
    fn on_input(&mut self, input: &Input, size: Size) -> Flow;
    /// Slow work a key asked for with [`Flow::Work`].
    fn work(&mut self);
    /// The timer: read the world again.
    fn tick(&mut self);
}

/// The terminal in raw mode; it goes back to how it was when this drops.
struct Raw {
    original: Termios,
}

impl Raw {
    fn enter() -> io::Result<Self> {
        let original = tcgetattr(stdin())?;
        let mut raw = original.clone();

        raw.make_raw();
        tcsetattr(stdin(), OptionalActions::Flush, &raw)?;

        Ok(Self { original })
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        match tcsetattr(stdin(), OptionalActions::Flush, &self.original) {
            Ok(()) | Err(_) => {}
        }
    }
}

fn write_out(text: &str) -> bool {
    let mut out = io::stdout().lock();

    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .is_ok()
}

fn size() -> Size {
    tcgetwinsize(stdout()).map_or(
        Size {
            height: 24,
            width: 80,
        },
        |found| Size {
            height: if found.ws_row == 0 {
                24
            } else {
                usize::from(found.ws_row)
            },
            width: if found.ws_col == 0 {
                80
            } else {
                usize::from(found.ws_col)
            },
        },
    )
}

enum Wait {
    Input(Vec<u8>),
    Tick,
    Gone,
}

fn wait_input(tick_ms: i64) -> Wait {
    let timeout = Timespec {
        tv_sec: tick_ms.div_euclid(1_000),
        tv_nsec: tick_ms.rem_euclid(1_000).saturating_mul(1_000_000),
    };
    let input = stdin();
    let mut fds = [PollFd::new(&input, PollFlags::IN)];

    match poll(&mut fds, Some(&timeout)) {
        Ok(0) | Err(rustix::io::Errno::INTR) => Wait::Tick,
        Ok(_) => {
            let mut buffer = [0_u8; 4096];

            match read(stdin(), &mut buffer) {
                Ok(0) | Err(_) => Wait::Gone,
                Ok(count) => Wait::Input(buffer.get(..count).unwrap_or_default().to_vec()),
            }
        }
        Err(_) => Wait::Gone,
    }
}

/// Paint the pane when its frame differs from the last one; false when the terminal is gone.
fn paint<P: Pane>(pane: &P, last: &mut String) -> bool {
    let at = size();
    let painted = frame(&pane.render(at), at.height, at.width);

    if painted == *last {
        return true;
    }

    let shown = write_out(&painted);

    *last = painted;

    shown
}

/// The inputs of one chunk, until a pane asks to stop reading it.
fn handle<P: Pane>(pane: &mut P, last: &mut String, bytes: &[u8]) -> Flow {
    for input in decode(&String::from_utf8_lossy(bytes)) {
        match pane.on_input(&input, size()) {
            Flow::Stay => {}
            Flow::DropRest => return Flow::DropRest,
            Flow::Work => {
                paint(pane, last);
                pane.work();
                // keys typed while it ran are not for the screen that is showing now
                match tcflush(stdin(), QueueSelector::IFlush) {
                    Ok(()) | Err(_) => {}
                }

                return Flow::Work;
            }
            Flow::Quit => return Flow::Quit,
        }
    }

    Flow::Stay
}

/// Run `pane` on the terminal until it quits or the terminal goes; `tick_ms` is how often it reads the world. Returns at once, with an error,
/// when there is no terminal.
///
/// # Errors
///
/// Fails when the terminal cannot be put in raw mode.
pub fn run<P: Pane>(pane: &mut P, tick_ms: i64) -> io::Result<()> {
    let _raw = Raw::enter()?;
    let mut last = String::new();

    write_out(ENTER_SCREEN);
    pane.tick();
    paint(pane, &mut last);

    loop {
        match wait_input(tick_ms) {
            Wait::Gone => break,
            Wait::Tick => pane.tick(),
            Wait::Input(bytes) => {
                if matches!(handle(pane, &mut last, &bytes), Flow::Quit) {
                    break;
                }
            }
        }

        if !paint(pane, &mut last) {
            break;
        }
    }

    write_out(LEAVE_SCREEN);

    Ok(())
}
