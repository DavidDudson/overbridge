//! The GUI windows connected to this daemon. Each window's `/events` stream holds a lease, so a window that
//! quits, crashes or is killed lets go of it the same way.

use std::time::Duration;

use tokio::sync::watch;

pub use ob_proto::identity::WINDOW_HEADER as HEADER;

/// How long no window may be connected before the last one counts as closed, so a reconnect is not a close.
pub const GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Default)]
pub struct Windows(watch::Sender<Count>);

/// The windows connected now and all that ever did, so one that came and went between two looks still shows.
#[derive(Debug, Clone, Copy, Default)]
struct Count {
    open: usize,
    ever: u64,
}

/// One connected window.
#[derive(Debug)]
pub struct Lease(watch::Sender<Count>);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0
            .send_modify(|count| count.open = count.open.saturating_sub(1));
    }
}

impl Windows {
    #[must_use]
    pub fn open(&self) -> Lease {
        self.0.send_modify(|count| {
            count.open = count.open.saturating_add(1);
            count.ever = count.ever.saturating_add(1);
        });

        Lease(self.0.clone())
    }

    #[must_use]
    pub fn any_open(&self) -> bool {
        self.0.borrow().open > 0
    }

    /// Resolves once a window is connected.
    pub async fn opened(&self) {
        let mut seen = self.0.subscribe();
        // the sender lives in `self`, so the wait cannot fail
        drop(seen.wait_for(|count| count.open > 0).await);
    }

    /// Resolves once a window was connected and none has been for `grace`. Never, without a window.
    pub async fn all_closed(&self, grace: Duration) {
        let mut seen = self.0.subscribe();
        loop {
            // the sender lives in `self`, so neither wait can fail
            let Ok(ever) = seen
                .wait_for(|count| count.ever > 0 && count.open == 0)
                .await
                .map(|count| count.ever)
            else {
                return;
            };
            let again = seen.wait_for(|count| count.ever != ever);
            if tokio::time::timeout(grace, again).await.is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn only_a_window_that_stays_gone_counts_as_closed() {
        let windows = Windows::default();
        let mut closed = std::pin::pin!(windows.all_closed(GRACE));
        let mut waits = async |for_secs| {
            tokio::time::timeout(Duration::from_secs(for_secs), &mut closed)
                .await
                .is_ok()
        };

        assert!(!waits(60).await, "no window was ever open");
        let (first, second) = (windows.open(), windows.open());
        drop(first);
        assert!(!waits(60).await, "one window is still open");
        drop(second);
        assert!(!waits(1).await, "inside the grace");
        let again = windows.open();
        assert!(!waits(60).await, "it reconnected");
        drop(again);
        assert!(waits(6).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_window_that_came_and_went_unseen_still_closes() {
        let windows = Windows::default();

        drop(windows.open());
        let closed = tokio::time::timeout(Duration::from_secs(6), windows.all_closed(GRACE)).await;

        assert_eq!(closed, Ok(()));
    }
}
