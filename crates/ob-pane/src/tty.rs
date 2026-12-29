use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ob_termtext::{PASTE_OFF, PASTE_ON, Paste};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::read;
use rustix::stdio::{stdin, stdout};
use rustix::termios::{
    OptionalActions, QueueSelector, Termios, tcflush, tcgetattr, tcgetwinsize, tcsetattr,
};

use crate::input::{Input, decode, decode_typed};
use crate::screen::{ENTER_SCREEN, LEAVE_SCREEN, frame};

const FRAME_MS: i64 = 100;
/// How long a half-read paste marker waits for its rest before it counts as typed.
const MARKER_WAIT: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub height: usize,
    pub width: usize,
}

/// Asks for a tick from outside the loop without waiting out the interval. Wakes that arrive before the loop reads them
/// make one tick.
#[derive(Debug, Clone)]
pub struct Waker {
    tx: Arc<UnixStream>,
}

impl Waker {
    /// Never blocks.
    pub fn wake(&self) {
        match (&*self.tx).write(&[1]) {
            Ok(_) | Err(_) => {}
        }
    }
}

#[derive(Debug)]
pub struct Wakes {
    rx: UnixStream,
}

impl Wakes {
    #[must_use]
    pub fn take(&self) -> bool {
        let mut buffer = [0_u8; 64];
        let mut woken = false;

        while matches!((&self.rx).read(&mut buffer), Ok(count) if count > 0) {
            woken = true;
        }

        woken
    }
}

/// # Errors
/// The pair of sockets cannot be made.
pub fn wakes() -> io::Result<(Waker, Wakes)> {
    let (tx, rx) = UnixStream::pair()?;

    tx.set_nonblocking(true)?;
    rx.set_nonblocking(true)?;

    Ok((Waker { tx: Arc::new(tx) }, Wakes { rx }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Stay,
    /// Keys pasted after the one that armed a confirmation must not answer it.
    DropRest,
    /// Paint, then call [`Pane::work`]; keys typed meanwhile are dropped.
    Work,
    Quit,
}

pub trait Pane {
    /// Each row is at most `size.width` columns.
    fn render(&self, size: Size) -> Vec<String>;
    fn on_input(&mut self, input: &Input, size: Size) -> Flow;
    fn work(&mut self);
    fn tick(&mut self);
    fn period_ms(&self) -> Option<i64> {
        None
    }
    /// Defaults to [`Pane::tick`].
    fn woken(&mut self) {
        self.tick();
    }
    fn animated(&self) -> bool {
        false
    }
    /// Whether pasted text is dropped instead of read as keys. Set it on every pane with an approval key.
    fn drops_pastes(&self) -> bool {
        false
    }
    /// Whether the pane closed itself (e.g. a key pressed from outside it); checked after each timer tick and wake.
    fn done(&self) -> bool {
        false
    }
}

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
    Woken,
    /// The wake source's other end closed; the loop goes on without it.
    Detached,
    Gone,
}

fn wait_input(tick_ms: i64, wakes: Option<&Wakes>) -> Wait {
    let timeout = Timespec {
        tv_sec: tick_ms.div_euclid(1_000),
        tv_nsec: tick_ms.rem_euclid(1_000).saturating_mul(1_000_000),
    };
    let input = stdin();
    let mut fds = vec![PollFd::new(&input, PollFlags::IN)];

    if let Some(source) = wakes {
        fds.push(PollFd::new(&source.rx, PollFlags::IN));
    }

    match poll(&mut fds, Some(&timeout)) {
        Ok(0) | Err(rustix::io::Errno::INTR) => Wait::Tick,
        Ok(_) if fds.first().is_some_and(|fd| fd.revents().is_empty()) => {
            if wakes.is_some_and(Wakes::take) {
                Wait::Woken
            } else if fds.get(1).is_some_and(|fd| !fd.revents().is_empty()) {
                Wait::Detached
            } else {
                Wait::Tick
            }
        }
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

/// Reads away what is waiting on stdin, keeping track of an open paste so its tail is never read as keys.
fn drain(mut paste: Paste) -> Paste {
    let none = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let input = stdin();
    let mut buffer = [0_u8; 4096];

    while matches!(
        poll(&mut [PollFd::new(&input, PollFlags::IN)], Some(&none)),
        Ok(1..)
    ) {
        match read(input, &mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => paste = paste.feed(buffer.get(..count).unwrap_or_default()).1,
        }
    }

    paste.mute()
}

/// Throws away what is waiting on stdin. A pane that drops pastes has to read it, to see where a paste ends.
fn discard(drops_pastes: bool, paste: Paste) -> Paste {
    if drops_pastes {
        return drain(paste);
    }
    match tcflush(stdin(), QueueSelector::IFlush) {
        Ok(()) | Err(_) => paste,
    }
}

/// Gives the inputs of one read to the pane, until it asks to stop reading them.
fn handle<P: Pane>(pane: &mut P, last: &mut String, paste: &mut Paste, inputs: &[Input]) -> Flow {
    for input in inputs {
        match pane.on_input(input, size()) {
            Flow::Stay => {}
            Flow::DropRest => return Flow::DropRest,
            Flow::Work => {
                paint(pane, last);
                pane.work();
                // keys typed while it ran are not for the screen that is showing now
                *paste = discard(pane.drops_pastes(), std::mem::take(paste));

                return Flow::Work;
            }
            Flow::Quit => return Flow::Quit,
        }
    }

    Flow::Stay
}

/// Runs until the pane quits or the terminal goes, reading the world every `tick_ms`. Returns at once, with an error,
/// when there is no terminal.
///
/// # Errors
/// The terminal cannot be put in raw mode.
pub fn run<P: Pane>(pane: &mut P, tick_ms: i64) -> io::Result<()> {
    drive(pane, tick_ms, None)
}

/// A wake runs [`Pane::woken`] without waiting out `tick_ms`.
///
/// # Errors
/// The terminal cannot be put in raw mode.
pub fn run_woken<P: Pane>(pane: &mut P, tick_ms: i64, wakes: &Wakes) -> io::Result<()> {
    drive(pane, tick_ms, Some(wakes))
}

fn after(every: Duration) -> Instant {
    let now = Instant::now();

    now.checked_add(every).unwrap_or(now)
}

fn left(due: Instant) -> i64 {
    let ms = due.saturating_duration_since(Instant::now()).as_millis();

    i64::try_from(ms).unwrap_or(i64::MAX).max(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Due {
    Frame,
    Tick,
}

const fn next_due(tick_left_ms: i64, animated: bool) -> (i64, Due) {
    if animated && tick_left_ms > FRAME_MS {
        (FRAME_MS, Due::Frame)
    } else {
        (tick_left_ms, Due::Tick)
    }
}

fn period<P: Pane>(pane: &P, tick_ms: i64) -> Duration {
    let ms = pane.period_ms().unwrap_or(tick_ms);

    Duration::from_millis(u64::try_from(ms).unwrap_or(0))
}

fn on_bytes<P: Pane>(
    pane: &mut P,
    last: &mut String,
    paste: &mut Paste,
    bytes: &[u8],
    tick_ms: i64,
) -> (Flow, Duration) {
    let inputs = if pane.drops_pastes() {
        let (inputs, next) = decode_typed(paste, bytes);

        *paste = next;
        inputs
    } else {
        decode(&String::from_utf8_lossy(bytes))
    };
    let flow = handle(pane, last, paste, &inputs);

    (flow, period(pane, tick_ms))
}

/// Gives the pane a paste marker head that nothing followed, as the keys it was.
fn release<P: Pane>(pane: &mut P, last: &mut String, paste: &mut Paste) -> Flow {
    let (typed, next) = std::mem::take(paste).idle();

    *paste = next;

    handle(pane, last, paste, &decode(&String::from_utf8_lossy(&typed)))
}

fn drive<P: Pane>(pane: &mut P, tick_ms: i64, source: Option<&Wakes>) -> io::Result<()> {
    let _raw = Raw::enter()?;
    let mut last = String::new();
    let mut wakes = source;
    let mut due = after(period(pane, tick_ms));

    let mut paste = Paste::default();
    // when a held paste marker head counts as typed; an early timeout, such as a resize, must not release it
    let mut marker_due = after(Duration::ZERO);

    write_out(ENTER_SCREEN);
    if pane.drops_pastes() {
        write_out(PASTE_ON);
    }
    pane.tick();
    paint(pane, &mut last);

    loop {
        // a wake does not move the timer's tick, or changes arriving faster than it would starve it
        let (wait_ms, on_timeout) = next_due(left(due), pane.animated());

        let wait_ms = if paste.holds_keys() {
            wait_ms.min(left(marker_due))
        } else {
            wait_ms
        };

        match wait_input(wait_ms, wakes) {
            Wait::Gone => break,
            Wait::Tick if paste.holds_keys() && Instant::now() >= marker_due => {
                if release(pane, &mut last, &mut paste) == Flow::Quit {
                    break;
                }
            }
            Wait::Tick => match on_timeout {
                Due::Frame => {}
                Due::Tick => {
                    pane.tick();
                    due = after(period(pane, tick_ms));
                }
            },
            Wait::Woken => pane.woken(),
            Wait::Detached => wakes = None,
            Wait::Input(bytes) => {
                let (flow, every) = on_bytes(pane, &mut last, &mut paste, &bytes, tick_ms);
                due = after(every);
                marker_due = after(MARKER_WAIT);

                if flow == Flow::Quit {
                    break;
                }
            }
        }

        if pane.done() || !paint(pane, &mut last) {
            break;
        }
    }

    if pane.drops_pastes() {
        write_out(PASTE_OFF);
    }
    write_out(LEAVE_SCREEN);

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pretty_assertions::assert_eq;

    use super::{Due, Flow, Input, Pane, Paste, Size, next_due, on_bytes};

    struct Switching(i64);

    impl Pane for Switching {
        fn render(&self, _: Size) -> Vec<String> {
            Vec::new()
        }

        fn on_input(&mut self, _: &Input, _: Size) -> Flow {
            self.0 = 1_000;

            Flow::Stay
        }

        fn work(&mut self) {}

        fn tick(&mut self) {}

        fn period_ms(&self) -> Option<i64> {
            Some(self.0)
        }
    }

    #[test]
    fn the_next_tick_follows_the_period_the_input_switched_to() {
        let mut pane = Switching(5_000);

        let mut paste = Paste::default();
        let next = on_bytes(&mut pane, &mut String::new(), &mut paste, b"v", 5_000);

        assert_eq!(next, (Flow::Stay, Duration::from_millis(1_000)));
    }

    #[test]
    fn an_animated_pane_repaints_between_ticks_and_an_idle_one_waits() {
        let cases = [
            (1_000, true, (100, Due::Frame)),
            (101, true, (100, Due::Frame)),
            (100, true, (100, Due::Tick)),
            (40, true, (40, Due::Tick)),
            (1_000, false, (1_000, Due::Tick)),
        ];

        for (left, animated, want) in cases {
            assert_eq!(next_due(left, animated), want, "{left} {animated}");
        }
    }
}
