use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::model::{Outcome, result_of};
use crate::store::{read_batch, update_batch};

const POLL: Duration = Duration::from_millis(500);
/// A new pane has this long to show up in the daemon's session list before `review` calls it closed.
const UI_GRACE_MS: u64 = 15_000;

pub struct Clock<'clock> {
    pub pid: u32,
    pub now_ms: &'clock dyn Fn() -> u64,
    /// None when the daemon cannot be asked.
    pub pane_open: &'clock dyn Fn() -> Option<bool>,
    pub pause: &'clock dyn Fn(Duration),
    pub open: &'clock dyn Fn() -> Option<String>,
}

impl std::fmt::Debug for Clock<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Clock")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Reviewed {
    #[serde(flatten)]
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
    #[serde(rename = "timedOut", skip_serializing_if = "std::ops::Not::not")]
    pub timed_out: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ReviewError(pub String);

#[derive(Clone, Copy)]
enum Ending {
    Decided,
    Closed,
    TimedOut,
}

fn finish(meta: &Path, ws: &str, ending: Ending) -> Reviewed {
    let outcome = result_of(&read_batch(meta, ws));

    drop(update_batch::<String>(meta, ws, |mut batch| {
        batch.mark_reported();

        Ok(batch)
    }));

    Reviewed {
        outcome,
        closed: matches!(ending, Ending::Closed),
        timed_out: matches!(ending, Ending::TimedOut),
    }
}

/// Ends when every proposal is decided, a note waits, the pane closes or time is up.
///
/// # Errors
/// There is nothing to review, or the pane could not be opened.
pub fn review(
    meta: &Path,
    ws: &str,
    timeout_seconds: u64,
    clock: &Clock<'_>,
) -> Result<Reviewed, ReviewError> {
    let first = read_batch(meta, ws);

    if first.proposals.is_empty() {
        return Err(ReviewError(
            "no proposals. Add some with propose_add first".to_owned(),
        ));
    }

    if first.ready_to_return() {
        return Ok(finish(meta, ws, Ending::Decided));
    }

    drop(update_batch::<String>(meta, ws, |mut batch| {
        batch.waiter = Some(clock.pid);

        Ok(batch)
    }));

    let outcome = wait(meta, ws, timeout_seconds, clock);

    drop(update_batch::<String>(meta, ws, |mut batch| {
        batch.waiter = None;

        Ok(batch)
    }));

    outcome
}

fn wait(
    meta: &Path,
    ws: &str,
    timeout_seconds: u64,
    clock: &Clock<'_>,
) -> Result<Reviewed, ReviewError> {
    let first = (clock.pane_open)();

    if first != Some(true)
        && let Some(error) = (clock.open)()
    {
        return Err(ReviewError(error));
    }

    let started = (clock.now_ms)();
    let deadline = started.saturating_add(timeout_seconds.saturating_mul(1000));
    let mut seen_ui = first == Some(true);
    let mut was_live = seen_ui;

    loop {
        let batch = read_batch(meta, ws);

        if batch.ready_to_return() {
            return Ok(finish(meta, ws, Ending::Decided));
        }

        // a daemon that cannot answer says nothing: the pane stays as last seen
        let live = (clock.pane_open)().unwrap_or(was_live);

        was_live = live;

        seen_ui = seen_ui || live;

        let now = (clock.now_ms)();
        let gone = if seen_ui {
            !live
        } else {
            now.saturating_sub(started) > UI_GRACE_MS
        };

        if gone {
            return Ok(finish(meta, ws, Ending::Closed));
        }

        if now >= deadline {
            return Ok(finish(meta, ws, Ending::TimedOut));
        }

        (clock.pause)(POLL);
    }
}
