//! `propose review` against a scratch meta folder with a fake clock, daemon session list and pane opener.

use std::cell::Cell;
use std::path::Path;

use ob_propose::{Batch, Clock, Kind, NewProposal, add, review, update_batch};
use pretty_assertions::assert_eq;

fn seeded(meta: &Path) {
    let item = NewProposal {
        dir: "/repo".to_owned(),
        file: "README.md".to_owned(),
        kind: Kind::Docs,
        why: "why".to_owned(),
        diff: "d".to_owned(),
        applied: false,
    };

    drop(update_batch::<String>(meta, "work", |batch: Batch| {
        Ok(add(&batch, vec![item]).0)
    }));
}

/// A clock that moves a minute per pause, so waits end without sleeping.
fn run(meta: &Path, timeout: u64, pane_open: &dyn Fn() -> Option<bool>) -> (bool, bool) {
    let now = Cell::new(0_u64);
    let now_ms = || now.get();
    let pause = |wait: std::time::Duration| {
        now.set(
            now.get()
                .saturating_add(60_000)
                .saturating_add(u64::try_from(wait.as_millis()).unwrap_or(0)),
        );
    };
    let open = || None;
    let clock = Clock {
        pid: 7,
        now_ms: &now_ms,
        pane_open,
        pause: &pause,
        open: &open,
    };

    match review(meta, "work", timeout, &clock) {
        Ok(done) => (done.closed, done.timed_out),
        Err(_) => (false, false),
    }
}

#[test]
fn a_live_pane_that_never_answers_times_out() {
    let meta = tempfile::tempdir();
    let Ok(meta) = meta else { return };

    seeded(meta.path());

    assert_eq!(run(meta.path(), 120, &|| Some(true)), (false, true));
}

#[test]
fn a_pane_the_daemon_never_lists_reads_as_closed_after_the_grace() {
    let Ok(meta) = tempfile::tempdir() else {
        return;
    };

    seeded(meta.path());

    assert_eq!(run(meta.path(), 1800, &|| Some(false)), (true, false));
}

#[test]
fn a_daemon_that_stops_answering_leaves_the_pane_as_last_seen() {
    let Ok(meta) = tempfile::tempdir() else {
        return;
    };

    seeded(meta.path());

    let asked = Cell::new(0_u32);
    let pane_open = || {
        asked.set(asked.get().saturating_add(1));

        (asked.get() == 1).then_some(true)
    };

    assert_eq!(run(meta.path(), 120, &pane_open), (false, true));
}

#[test]
fn nothing_to_review_is_an_error() {
    let Ok(meta) = tempfile::tempdir() else {
        return;
    };
    let now_ms = || 0;
    let pane_open = || Some(true);
    let pause = |_: std::time::Duration| {};
    let open = || None;
    let clock = Clock {
        pid: 1,
        now_ms: &now_ms,
        pane_open: &pane_open,
        pause: &pause,
        open: &open,
    };

    assert_eq!(
        review(meta.path(), "work", 5, &clock)
            .map(|_| ())
            .map_err(|error| error.to_string()),
        Err("no proposals. Add some with propose_add first".to_owned())
    );
}
