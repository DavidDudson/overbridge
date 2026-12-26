//! Wakes the pane between timer ticks: the server's change stream and the state file.
//!
//! Each source calls a [`Waker`]; wakes during a tick make one more tick. A wake never replaces the
//! timer: the poll also runs the reaper, reopens orchestration tabs and starts the sweep fallback, which no event announces.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ob_feed::link::{Backoff, Settings, follow};
use ob_feed::{Feed, Update};
use ob_pane::Waker;

/// Least time between wakes from one source: a burst is one tick.
const GAP: Duration = Duration::from_millis(100);

const WATCH: Duration = Duration::from_millis(100);

/// State file pause after a wake, so the pane's own writes do not wake it again.
const QUIET: Duration = Duration::from_secs(1);

/// Silence that marks the stream broken: three of the daemon's 15 s heartbeats.
const STREAM_IDLE: Duration = Duration::from_secs(45);

/// Reconnect wait: first and cap.
const RECONNECT: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(5));

/// The greeting is not a change.
#[must_use]
pub fn is_change(update: &Update) -> bool {
    !matches!(update, Update::Hello(_))
        && !matches!(update, Update::Changed(name) if name == "applogs")
}

/// Write time and length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    written: SystemTime,
    len: u64,
}

/// None when unreadable.
#[must_use]
pub fn stamp_of(file: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(file).ok()?;

    Some(Stamp {
        written: meta.modified().ok()?,
        len: meta.len(),
    })
}

/// The first stamp is the baseline, not a change.
#[derive(Debug, Default, Clone, Copy)]
pub struct StateWatch {
    primed: bool,
    last: Option<Stamp>,
}

impl StateWatch {
    pub fn changed(&mut self, now: Option<Stamp>) -> bool {
        let moved = self.primed && self.last != now;

        self.primed = true;
        self.last = now;

        moved
    }
}

/// `events` is the server's socket. The threads end with the process.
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

/// Reconnects with growing waits; one `Feed` lives across reconnects.
fn stream(sock: &Path, waker: &Waker) {
    let mut backoff = Backoff::new(RECONNECT.0, RECONNECT.1);
    let mut feed = Feed::new();
    let link = Settings {
        headers: "",
        idle: STREAM_IDLE,
        cut: None,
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
