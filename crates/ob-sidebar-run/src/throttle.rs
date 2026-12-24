//! Whether a tick polls: always on the focused tab, every `mux.hidden-poll` on a hidden one; the first tick after a tab is shown catches up.

use std::path::PathBuf;

use ob_mux::tmux::Mux;
use ob_mux::view;

pub struct Throttle<'a> {
    mux: &'a dyn Mux,
    meta: PathBuf,
    own: String,
    hidden_poll_ms: i64,
    now_ms: Box<dyn Fn() -> i64 + 'a>,
    last_ms: Option<i64>,
}

impl std::fmt::Debug for Throttle<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Throttle")
            .field("own", &self.own)
            .field("hidden_poll_ms", &self.hidden_poll_ms)
            .finish_non_exhaustive()
    }
}

impl<'a> Throttle<'a> {
    /// Reads the shared view under `meta`; a hidden tab polls every `hidden_poll_ms`.
    #[must_use]
    pub fn new(
        mux: &'a dyn Mux,
        meta: PathBuf,
        own: &str,
        hidden_poll_ms: i64,
        now_ms: Box<dyn Fn() -> i64 + 'a>,
    ) -> Self {
        Self {
            mux,
            meta,
            own: own.to_owned(),
            hidden_poll_ms,
            now_ms,
            last_ms: None,
        }
    }

    /// Always true the first time; a true answer counts as a poll.
    pub fn due(&mut self) -> bool {
        let now_ms = (self.now_ms)();
        let shared = view::read(&self.meta, self.mux, now_ms);
        let due = self.last_ms.is_none_or(|last| {
            view::should_poll(&self.own, &shared, last, now_ms, self.hidden_poll_ms)
        });

        if due {
            self.last_ms = Some(now_ms);
        }

        due
    }
}
