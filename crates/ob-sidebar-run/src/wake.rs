//! What asks the pane for a tick between its timer's: the server's change stream and the state file (`subscribeEvents` and `watchState` of the TS sidebar).
//!
//! Each source calls a [`Waker`]; wakes that arrive while a tick runs make one more tick. A wake never replaces the timer: the poll also runs the
//! reaper, reopens orchestration tabs and starts the sweep fallback, which no event announces.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ob_feed::link::{Backoff, Settings, follow};
use ob_feed::{Feed, Update};
use ob_pane::Waker;

/// The least time between two wakes from one source: a burst of changes is one tick, as the TS sidebar's one tick per frame.
const GAP: Duration = Duration::from_millis(100);

/// How often the state file is looked at.
const WATCH: Duration = Duration::from_millis(100);

/// How long the state file is left alone after a wake, so the pane's own writes do not wake it again.
const QUIET: Duration = Duration::from_secs(1);

/// How long the change stream may be silent before it counts as broken: three of the daemon's 15 s heartbeats.
const STREAM_IDLE: Duration = Duration::from_secs(45);

/// Where a reconnect waits, from the first failure to the cap.
const RECONNECT: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(5));

/// Whether a frame of the change stream is a change: the greeting is not.
#[must_use]
pub const fn is_change(update: &Update) -> bool {
    !matches!(update, Update::Hello(_))
}

/// What a state file looked like: when it was written and how long it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    written: SystemTime,
    len: u64,
}

/// The stamp of `file`; none when it cannot be read.
#[must_use]
pub fn stamp_of(file: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(file).ok()?;

    Some(Stamp {
        written: meta.modified().ok()?,
        len: meta.len(),
    })
}

/// Tells when a stamp differs from the one before. The first stamp is the baseline, not a change.
#[derive(Debug, Default, Clone, Copy)]
pub struct StateWatch {
    primed: bool,
    last: Option<Stamp>,
}

impl StateWatch {
    /// Whether `now` differs from the last stamp given.
    pub fn changed(&mut self, now: Option<Stamp>) -> bool {
        let moved = self.primed && self.last != now;

        self.primed = true;
        self.last = now;

        moved
    }
}

/// Wake on every change of the file `state` and, when `events` names the server's socket, of the server's change stream. The threads end with the process.
pub(crate) fn start(waker: &Waker, state: PathBuf, events: Option<PathBuf>) {
    let from_file = waker.clone();

    std::thread::spawn(move || {
        let mut watch = StateWatch::default();

        loop {
            if watch.changed(stamp_of(&state)) {
                from_file.wake();
                // the poll this wake starts writes the state too: whatever lands in the quiet is the timer's to read, so the pane never wakes itself
                std::thread::park_timeout(QUIET);
                let _quiet = watch.changed(stamp_of(&state));
            }

            std::thread::park_timeout(WATCH);
        }
    });

    if let Some(sock) = events {
        let from_stream = waker.clone();

        std::thread::spawn(move || stream(&sock, &from_stream));
    }
}

/// Keep the change stream open, waiting longer between attempts while the server is away. One `Feed` lives across reconnects.
fn stream(sock: &Path, waker: &Waker) {
    let mut backoff = Backoff::new(RECONNECT.0, RECONNECT.1);
    let mut feed = Feed::new();
    let link = Settings {
        headers: "",
        idle: STREAM_IDLE,
    };

    loop {
        let mut opened = false;
        let ended = follow(
            sock,
            &mut feed,
            &link,
            &mut || opened = true,
            &mut |update| {
                if is_change(&update) {
                    waker.wake();
                    std::thread::park_timeout(GAP);
                }
            },
        );

        match ended {
            Ok(()) | Err(_) => {}
        }

        if opened {
            backoff.reset();
        }

        // a stream that opened and ended may have missed a change before it closed
        if opened {
            waker.wake();
        }

        std::thread::park_timeout(backoff.wait());
    }
}
