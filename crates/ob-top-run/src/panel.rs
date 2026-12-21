//! What the explore panel adds to the host: its terminal button and the sync that keeps the checkout current.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use ob_explore::{Panes, toggle_terminal};
use ob_top_cmd::{Done, Job};

/// How often the chosen repo's checkout is fast-forwarded while its tab is focused.
pub(crate) const SYNC_MS: u64 = 300_000;

/// How long a sync's message stays on the message row.
pub(crate) const MESSAGE_MS: u64 = 15_000;

/// A sync that runs longer than this is killed.
pub(crate) const SYNC_LIMIT: Duration = Duration::from_secs(300);

/// What a sync said, as the message row shows it: empty on a quiet success.
pub(crate) fn sync_message(done: std::io::Result<ob_spawn::Captured>) -> String {
    match done {
        Ok(found) if found.success => found.stderr.trim().to_owned(),
        Ok(found) => {
            let said = found.stderr.trim();

            format!(
                "sync failed: {}",
                if said.is_empty() {
                    "exited with an error"
                } else {
                    said
                }
            )
        }
        Err(fault) => format!("sync failed: {fault}"),
    }
}

/// Runs `explore sync <repo>` in a child, at most one at a time: a request while one runs is dropped.
pub(crate) struct Syncer {
    run: Arc<dyn Fn() -> String + Send + Sync>,
    busy: Arc<AtomicBool>,
    said: Arc<Mutex<Option<String>>>,
}

impl Syncer {
    pub(crate) fn new(run: Arc<dyn Fn() -> String + Send + Sync>) -> Self {
        Self {
            run,
            busy: Arc::new(AtomicBool::new(false)),
            said: Arc::new(Mutex::new(None)),
        }
    }

    /// Start a sync; none when one already runs.
    pub(crate) fn start(&self) -> Option<JoinHandle<()>> {
        if self.busy.swap(true, Ordering::SeqCst) {
            return None;
        }
        let (run, busy, said) = (
            Arc::clone(&self.run),
            Arc::clone(&self.busy),
            Arc::clone(&self.said),
        );

        Some(std::thread::spawn(move || {
            let message = run();

            if !message.is_empty()
                && let Ok(mut slot) = said.lock()
            {
                *slot = Some(message);
            }

            busy.store(false, Ordering::SeqCst);
        }))
    }

    /// What the last finished sync said, once.
    pub(crate) fn take(&self) -> Option<String> {
        self.said.lock().ok().and_then(|mut slot| slot.take())
    }
}

/// What the explore panel adds to the host: its terminal button and its sync.
pub(crate) struct Panel<'a> {
    repo: String,
    terminals: Panes<'a>,
    sync: Syncer,
    last_sync_ms: u64,
    held: Option<(String, u64)>,
    done: Option<Done>,
}

impl<'a> Panel<'a> {
    pub(crate) fn new(repo: &str, terminals: Panes<'a>, sync: Syncer, now_ms: u64) -> Self {
        // the first sync runs while the panel opens; the handle is not waited for
        drop(sync.start());

        Self {
            repo: repo.to_owned(),
            terminals,
            sync,
            last_sync_ms: now_ms,
            held: None,
            done: None,
        }
    }

    /// The timer: collect what a sync said, and start the next one every `SYNC_MS` while the tab is focused.
    pub(crate) fn tick(&mut self, now_ms: u64, focused: bool) {
        if let Some(message) = self.sync.take() {
            self.held = Some((message, now_ms));
        }

        if focused && now_ms.saturating_sub(self.last_sync_ms) >= SYNC_MS {
            self.last_sync_ms = now_ms;
            drop(self.sync.start());
        }
    }

    /// The sync's message while it is fresh.
    pub(crate) fn message(&self, now_ms: u64) -> Option<&str> {
        self.held
            .as_ref()
            .filter(|(_, at)| now_ms.saturating_sub(*at) < MESSAGE_MS)
            .map(|(text, _)| text.as_str())
    }

    /// The terminal button: show or hide the repo's terminal; the run is over at once.
    pub(crate) fn press(&mut self, job: &Job) {
        let failed = toggle_terminal(&self.repo, &self.terminals);

        self.done = Some(Done {
            job: job.clone(),
            ok: failed.is_none(),
            message: failed.unwrap_or_default(),
        });
    }

    pub(crate) const fn take_done(&mut self) -> Option<Done> {
        self.done.take()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use ob_spawn::Captured;
    use pretty_assertions::assert_eq;

    use super::*;

    fn captured(success: bool, stderr: &str) -> Captured {
        Captured {
            success,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        }
    }

    #[test]
    fn a_sync_says_nothing_on_a_quiet_success() {
        assert_eq!(sync_message(Ok(captured(true, "  \n"))), "");
        assert_eq!(
            sync_message(Ok(captured(true, "fast-forwarded\n"))),
            "fast-forwarded"
        );
        assert_eq!(
            sync_message(Ok(captured(false, "dirty tree\n"))),
            "sync failed: dirty tree"
        );
        assert_eq!(
            sync_message(Ok(captured(false, ""))),
            "sync failed: exited with an error"
        );
    }

    #[test]
    fn one_sync_runs_at_a_time() {
        let (release, gate) = channel::<()>();
        let gate = Mutex::new(gate);
        let calls = Arc::new(Mutex::new(0_u32));
        let counted = Arc::clone(&calls);
        let sync = Syncer::new(Arc::new(move || {
            if let Ok(mut count) = counted.lock() {
                *count += 1;
            }
            // held until the test lets go
            if let Ok(gate) = gate.lock() {
                gate.recv().unwrap_or_default();
            }

            "synced".to_owned()
        }));
        let first = sync.start();

        assert!(first.is_some());
        assert!(sync.start().is_none(), "a second request joins the first");

        release.send(()).unwrap_or_default();
        if let Some(handle) = first {
            drop(handle.join());
        }

        assert_eq!(sync.take(), Some("synced".to_owned()));
        assert_eq!(sync.take(), None);
        assert_eq!(calls.lock().map(|count| *count).ok(), Some(1));
    }
}
