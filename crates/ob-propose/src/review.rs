//! `propose review`: wait for the user to decide, and `propose open`: show the review pane where the diff is
//! (`src/change-proposal-cmd.ts` `review`, `src/change-proposal-run.ts` `showReview`).

use std::path::Path;
use std::time::Duration;

use ob_mux::tmux::{Direction, Mux, NewPane};
use ob_ws::{find_pane, pane_title};
use serde::Serialize;

use crate::model::{Outcome, result_of};
use crate::store::{read_batch, update_batch};

/// How often `review` looks at the batch.
const POLL: Duration = Duration::from_millis(500);
/// How long a freshly opened pane has to show up in the daemon's session list before `review` calls it closed.
const UI_GRACE_MS: u64 = 15_000;

/// What `review` needs from the process: the clock, whether the daemon hosts the review pane, sleeping, and opening the pane.
pub struct Clock<'clock> {
    pub pid: u32,
    pub now_ms: &'clock dyn Fn() -> u64,
    /// Whether the daemon runs the review pane's session right now; none when the daemon cannot be asked.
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

/// The result of a `review` call: the batch outcome, flagged when the pane closed or the wait ran out.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Reviewed {
    #[serde(flatten)]
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
    #[serde(rename = "timedOut", skip_serializing_if = "std::ops::Not::not")]
    pub timed_out: bool,
}

/// Why a `review` call could not wait.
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

/// Waits for the user: until every proposal is decided, a note is waiting for the agent, the pane is closed or the time is up.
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
            "no proposals: add some with propose_add first".to_owned(),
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

        // a daemon that cannot answer says nothing: the pane stays as it was last seen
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

/// The title of the floating review pane.
#[must_use]
pub fn review_title(ws: &str) -> String {
    format!("{} (propose)", pane_title(ws, "diff"))
}

/// Shows the review pane in `ws`'s tab, in place of the diff. An error message when it could not; none when it is open.
///
/// `open` is the daemon's word that the review pane's session already runs.
#[must_use]
pub fn show_review(
    ws: &str,
    mux: &dyn Mux,
    own: &[String],
    cwd: &Path,
    open: bool,
) -> Option<String> {
    let panes = mux.list_panes();
    let title = review_title(ws);
    let column = find_pane(&panes, ws, "diff");

    // the pane that shows the review is selected in every case, or the user's keys never reach it
    if open {
        if let Some(column) = column {
            mux.focus_pane(&column.id);
        }

        return None;
    }

    if let Some(column) = column {
        let mut command = own.to_vec();

        command.extend(["propose-ui", "--ws", ws, "--pane"].map(str::to_owned));

        if !mux.respawn_pane(&column.id, &command) {
            return Some("could not open the review in the diff column".to_owned());
        }

        mux.focus_pane(&column.id);

        return None;
    }

    let anchor = mux
        .own_pane_id()
        .map(str::to_owned)
        .or_else(|| find_pane(&panes, ws, "claude").map(|pane| pane.id.clone()))
        .unwrap_or_default();
    let mut command = own.to_vec();

    command.extend(["propose-ui", "--ws", ws].map(str::to_owned));

    let opened = mux.new_pane(&NewPane {
        anchor,
        direction: Direction::Right,
        title,
        cwd: cwd.to_string_lossy().into_owned(),
        command,
        floating: true,
        size: None,
    });

    (!opened).then(|| {
        format!(
            "could not open the review pane: run `overbridge propose-ui --ws {ws}` in a terminal"
        )
    })
}

/// `text` as one line: a control character would submit early or drive the TUI, so each run becomes a space.
fn flat_line(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;

    for letter in text.chars() {
        if matches!(u32::from(letter), 0..=0x1f | 0x7f) {
            gap = true;
        } else {
            if gap {
                out.push(' ');
                gap = false;
            }

            out.push(letter);
        }
    }

    out.trim().to_owned()
}

/// Types `text`, flattened to one line, into `ws`'s agent pane and submits it; false when there is no such pane or the multiplexer refuses.
#[must_use]
pub fn type_into(ws: &str, mux: &dyn Mux, text: &str) -> bool {
    find_pane(&mux.list_panes(), ws, "claude")
        .is_some_and(|pane| mux.send_text(&pane.id, &flat_line(text)))
}
