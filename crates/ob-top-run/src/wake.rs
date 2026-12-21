//! What asks the pane for a read between its timer's: the server's change stream, which names `top:<ws>` when the workspace's cache changed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_feed::link::{Backoff, Settings, follow};
use ob_feed::{Feed, Update};
use ob_pane::Waker;

/// The least time between two wakes: a burst of changes is one read.
const GAP: Duration = Duration::from_millis(100);

/// How long the stream may be silent before it counts as broken: three of the daemon's 15 s heartbeats.
const STREAM_IDLE: Duration = Duration::from_secs(45);

/// Where a reconnect waits, from the first failure to the cap.
const RECONNECT: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(5));

/// Whether `update` asks for a read of the view `key`: its change, or a reload of everything.
pub(crate) fn concerns(update: &Update, key: &str) -> bool {
    match update {
        Update::Changed(changed) => changed == key,
        Update::Reload => true,
        Update::Hello(_) => false,
    }
}

/// Wake on every change of the view `key` on the server's stream. The thread ends with the process.
pub(crate) fn start(waker: &Waker, sock: PathBuf, key: String) {
    let waker = waker.clone();

    std::thread::spawn(move || stream(&sock, &waker, &key));
}

fn stream(sock: &Path, waker: &Waker, key: &str) {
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
                if concerns(&update, key) {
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
            // a stream that opened and ended may have missed a change before it closed
            waker.wake();
        }

        std::thread::park_timeout(backoff.wait());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_workspaces_view_wakes_the_pane() {
        let own = "top:w1";

        assert!(concerns(&Update::Changed("top:w1".to_owned()), own));
        assert!(!concerns(&Update::Changed("top:w2".to_owned()), own));
        assert!(!concerns(&Update::Hello(1), own));
        assert!(concerns(&Update::Reload, own));
    }
}
