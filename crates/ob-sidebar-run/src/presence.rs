//! The pane's presence ping: it tells the server a sidebar is open, so the server stays up and starts when it is down.
//!
//! The ping is a blocking call, so it runs on a thread of its own and never holds a poll; one ping is in flight at a time.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The call that reaches the server, given how long to wait for it.
pub type Ping = dyn Fn(Duration) + Send + Sync;

/// A ping that runs at most every `every_ms`.
pub struct Presence<'a> {
    every_ms: u64,
    last: Option<u64>,
    now_ms: Box<dyn Fn() -> u64 + 'a>,
    ping: Box<dyn FnMut() + 'a>,
}

impl std::fmt::Debug for Presence<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Presence")
            .field("every_ms", &self.every_ms)
            .finish_non_exhaustive()
    }
}

impl<'a> Presence<'a> {
    /// A presence that calls `ping` at most every `every_ms` of `now_ms`.
    #[must_use]
    pub fn new(
        every_ms: u64,
        now_ms: Box<dyn Fn() -> u64 + 'a>,
        ping: Box<dyn FnMut() + 'a>,
    ) -> Self {
        Self {
            every_ms,
            last: None,
            now_ms,
            ping,
        }
    }

    /// One poll's turn: ping when none was sent yet, when `every_ms` has passed, or when the clock went back.
    pub fn beat(&mut self) {
        let now = (self.now_ms)();
        let due = self
            .last
            .is_none_or(|at| now < at || now.saturating_sub(at) >= self.every_ms);

        if due {
            self.last = Some(now);
            (self.ping)();
        }
    }
}

/// Clears the in-flight flag when the ping thread ends, also by a panic.
struct Landed(Arc<AtomicBool>);

impl Drop for Landed {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// A ping that runs `ping(timeout)` on its own thread, and does nothing while the last one is still out.
pub fn in_background(ping: Arc<Ping>, timeout: Duration) -> impl FnMut() {
    let flying = Arc::new(AtomicBool::new(false));

    move || {
        if flying.swap(true, Ordering::AcqRel) {
            return;
        }

        let (call, landed) = (Arc::clone(&ping), Arc::clone(&flying));
        let started = std::thread::Builder::new().spawn(move || {
            let _landed = Landed(landed);

            call(timeout);
        });

        if started.is_err() {
            flying.store(false, Ordering::Release);
        }
    }
}
