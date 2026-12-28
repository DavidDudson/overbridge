//! The socket half: a connect that gives up, and reads and writes under a deadline.

use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::deadline_after;

/// The most one write call is given, so the deadline is looked at between pieces.
const WRITE_CHUNK: usize = 16 * 1024;
/// How long to wait before asking a full accept backlog again.
const CONNECT_RETRY: Duration = Duration::from_millis(2);

/// A stream whose every read and write waits at most `idle` and never past `deadline`: a socket timeout is idle time,
/// so a peer that drains a little at a time would otherwise stretch a call without bound.
pub(crate) struct Timed {
    stream: UnixStream,
    idle: Duration,
    deadline: Option<Instant>,
}

impl Timed {
    pub(crate) const fn new(stream: UnixStream, idle: Duration, deadline: Option<Instant>) -> Self {
        Self {
            stream,
            idle,
            deadline,
        }
    }

    fn wait(&self) -> io::Result<Duration> {
        let left = match self.deadline {
            Some(deadline) => deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(timed_out)?,
            None => self.idle,
        };

        Ok(left.min(self.idle).max(Duration::from_millis(1)))
    }
}

fn timed_out() -> io::Error {
    ErrorKind::TimedOut.into()
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.stream.set_read_timeout(Some(self.wait()?)) {
            // macOS refuses a timeout once the peer has closed; what it sent is still there to read
            Err(error) if error.kind() != ErrorKind::InvalidInput => return Err(error),
            Ok(()) | Err(_) => {}
        }
        self.stream.read(buf)
    }
}

impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.wait()?))?;
        // one call may run on for as long as the peer keeps making room, so each is a small piece
        self.stream.write(buf.get(..WRITE_CHUNK).unwrap_or(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// Connect, giving up after `timeout`. The stream is blocking, with no timeouts set.
///
/// std's `connect` blocks while the server's accept backlog is full and cannot be cancelled, so this connects without
/// blocking and asks again until the deadline: nothing is left running behind a call.
///
/// # Errors
/// The socket cannot be reached in time.
pub fn connect(sock: &Path, timeout: Duration) -> io::Result<UnixStream> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::io::{Errno, FdFlags, fcntl_setfd, ioctl_fionbio};
    use rustix::net::{AddressFamily, SocketAddrUnix, SocketType, connect, socket};

    let addr = SocketAddrUnix::new(sock)?;
    // `SocketFlags::CLOEXEC` and `NONBLOCK` do not exist on macOS, so the flags are set after `socket`
    let fd = socket(AddressFamily::UNIX, SocketType::STREAM, None)?;
    fcntl_setfd(&fd, FdFlags::CLOEXEC)?;
    ioctl_fionbio(&fd, true)?;
    let end = deadline_after(timeout);
    let left = || {
        end.checked_duration_since(Instant::now())
            .ok_or_else(timed_out)
    };
    loop {
        match connect(&fd, &addr) {
            Ok(()) => break,
            // a full backlog leaves no connection pending, so ask again; an empty poll is the pause
            Err(Errno::AGAIN | Errno::INTR) => {
                let pause = left()?.min(CONNECT_RETRY);
                let wait = Timespec {
                    tv_sec: 0,
                    tv_nsec: i64::from(pause.subsec_nanos()),
                };
                let _ready = poll(&mut [], Some(&wait)).is_ok();
            }
            // a connect still under way finishes when the socket turns writable
            Err(Errno::INPROGRESS) => {
                let left = left()?;
                let wait = Timespec {
                    tv_sec: i64::try_from(left.as_secs()).unwrap_or(i64::MAX),
                    tv_nsec: i64::from(left.subsec_nanos()),
                };
                let mut fds = [PollFd::new(&fd, PollFlags::OUT)];
                if poll(&mut fds, Some(&wait))? == 0 {
                    return Err(timed_out());
                }
                break;
            }
            Err(error) => return Err(error.into()),
        }
    }
    let stream = UnixStream::from(fd);
    stream.set_nonblocking(false)?;

    Ok(stream)
}
