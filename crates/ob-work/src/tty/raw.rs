//! The controlling terminal in raw mode, read with a timeout so a loop can notice a resize.

use std::io::{self, Write as _};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};

use super::Terminal;
use super::style::{ENTER_SCREEN, LEAVE_SCREEN};

/// Raw mode on stdin and the alternate screen on stdout, both undone when this drops.
pub(crate) struct Screen {
    saved: Termios,
}

impl Screen {
    pub(crate) fn enter() -> io::Result<Self> {
        let stdin = io::stdin();
        let saved = tcgetattr(&stdin)?;
        let mut raw = saved.clone();

        raw.make_raw();
        tcsetattr(&stdin, OptionalActions::Now, &raw)?;

        let mut out = io::stdout();

        out.write_all(ENTER_SCREEN.as_bytes())?;
        out.flush()?;

        Ok(Self { saved })
    }
}

impl Terminal for Screen {
    fn size(&self) -> (usize, usize) {
        let found = tcgetwinsize(io::stdout()).ok();
        let cols = found.map_or(0, |size| usize::from(size.ws_col));
        let rows = found.map_or(0, |size| usize::from(size.ws_row));

        (
            if cols == 0 { 80 } else { cols },
            if rows == 0 { 24 } else { rows },
        )
    }

    fn read(&mut self, wait: Duration) -> Option<Vec<u8>> {
        let stdin = io::stdin();
        let timeout = Timespec {
            tv_sec: i64::try_from(wait.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: i64::from(wait.subsec_nanos()),
        };
        let mut fds = [PollFd::new(&stdin, PollFlags::IN)];

        match poll(&mut fds, Some(&timeout)) {
            Ok(0) | Err(rustix::io::Errno::INTR) => return Some(Vec::new()),
            Ok(_) => {}
            Err(_) => return None,
        }

        let mut buffer = [0_u8; 4096];

        match rustix::io::read(&stdin, &mut buffer) {
            Ok(0) | Err(_) => None,
            Ok(count) => Some(buffer.get(..count).unwrap_or_default().to_vec()),
        }
    }

    fn write(&mut self, frame: &str) {
        let mut out = io::stdout();

        drop(out.write_all(frame.as_bytes()));
        drop(out.flush());
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let stdin = io::stdin();

        tcsetattr(&stdin, OptionalActions::Now, &self.saved).unwrap_or_default();
        self.write(LEAVE_SCREEN);
    }
}
