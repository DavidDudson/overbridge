//! The real terminal under the viewer: raw mode on stdin, the size from the tty, and input read on a thread so the loop can wake on a timer.

use std::io::{IsTerminal as _, Read as _, Write as _};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};

use super::session::{Term, Wake};

const FALLBACK_SIZE: (usize, usize) = (80, 24);

pub(super) struct Tty {
    input: Receiver<Vec<u8>>,
    saved: Termios,
}

impl Tty {
    /// Takes the terminal; None when stdin or stdout is not one (a viewer that cannot be shown returns so the caller can back off).
    pub(super) fn open() -> Option<Self> {
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            return None;
        }
        let saved = tcgetattr(rustix::stdio::stdin()).ok()?;
        let mut raw = saved.clone();

        raw.make_raw();
        tcsetattr(rustix::stdio::stdin(), OptionalActions::Now, &raw).ok()?;
        let (sender, input) = channel();

        std::thread::spawn(move || pump(&sender));

        Some(Self { input, saved })
    }
}

/// Reads stdin until it ends, handing each read to the loop.
fn pump(sender: &Sender<Vec<u8>>) {
    let mut stdin = std::io::stdin().lock();
    let mut buf = [0_u8; 1024];

    while let Ok(read) = stdin.read(&mut buf) {
        match buf.get(..read) {
            Some(bytes) if !bytes.is_empty() && sender.send(bytes.to_vec()).is_ok() => {}
            _ => break,
        }
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        tcsetattr(rustix::stdio::stdin(), OptionalActions::Now, &self.saved).unwrap_or_default();
    }
}

impl Term for Tty {
    fn size(&self) -> (usize, usize) {
        tcgetwinsize(rustix::stdio::stdout())
            .ok()
            .filter(|size| size.ws_col > 0 && size.ws_row > 0)
            .map_or(FALLBACK_SIZE, |size| {
                (usize::from(size.ws_col), usize::from(size.ws_row))
            })
    }

    fn write(&mut self, text: &str) {
        let mut out = std::io::stdout().lock();

        drop(out.write_all(text.as_bytes()));
        drop(out.flush());
    }

    fn next(&mut self, wait: Duration) -> Wake {
        match self.input.recv_timeout(wait) {
            Ok(bytes) => Wake::Input(String::from_utf8_lossy(&bytes).into_owned()),
            Err(RecvTimeoutError::Timeout) => Wake::Idle,
            Err(RecvTimeoutError::Disconnected) => Wake::Closed,
        }
    }

    fn now_ms(&self) -> i64 {
        ob_turn::now_ms()
    }
}
