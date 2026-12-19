//! `decide`: what the daemon runs for `request.approve`, over a real folder tree and a fake spawn.

use pretty_assertions::assert_eq;

use super::decide_shown;
use crate::reply::Facts;
use crate::run::RunCtx;
use crate::run::testkit::{ID, NOW, Rig, finished, rig, store, strings, with_runner};
use crate::store::read_request;

/// Decide as the daemon does: not under an agent, no terminal to confirm at.
fn decide(rig: &Rig, ctx: &RunCtx<'_>, words: &[&str]) -> (i32, String) {
    let now = || NOW;
    let sleep = |_ms: i64| {};
    let facts = Facts {
        meta: &rig.meta,
        ws: None,
        now: &now,
        sleep: &sleep,
        enabled: true,
        under_agent: false,
        admin: false,
        confirm: None,
        runner: ctx,
        remote: None,
    };
    let reply = decide_shown(&strings(words), &facts, NOW);

    (reply.code, reply.text)
}

#[test]
fn two_frontends_approving_one_request_run_it_once() {
    let rig = rig();
    let record = store(&rig, |_| {});
    let (first, second) = with_runner(&rig, &finished(Some(0), "ok"), |ctx| {
        (
            decide(&rig, ctx, &["approve", ID, &record.digest]),
            decide(&rig, ctx, &["approve", ID, &record.digest]),
        )
    });

    assert_eq!(
        (first.0, second.0, rig.calls.borrow().len()),
        (0, 1, 1),
        "{first:?} {second:?}"
    );
}

#[test]
fn a_request_that_changed_since_it_was_shown_is_not_run() {
    let rig = rig();
    let _record = store(&rig, |_| {});
    let got = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        decide(&rig, ctx, &["approve", ID, "not-the-digest"])
    });

    assert_eq!((got.0, rig.calls.borrow().len()), (1, 0), "{got:?}");
}

#[test]
fn a_denial_settles_the_request_without_running_it() {
    let rig = rig();
    let record = store(&rig, |_| {});
    let got = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        decide(&rig, ctx, &["deny", ID, &record.digest])
    });

    assert_eq!(
        (
            got,
            read_request(&rig.meta, ID).map(|found| found.status.name()),
            rig.calls.borrow().len()
        ),
        ((0, "denied".to_owned()), Some("denied"), 0)
    );
}

#[test]
fn a_tainted_request_is_never_approved_for_the_workspace() {
    let rig = rig();
    let record = store(&rig, |found| {
        found.tainted = true;
        found.taint = strings(&["web page"]);
    });
    let got = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        decide(&rig, ctx, &["workspace", ID, &record.digest])
    });

    assert_eq!((got.0, rig.calls.borrow().len()), (1, 0), "{got:?}");
}

#[test]
fn words_that_are_not_a_decision_are_refused() {
    let rig = rig();
    let got = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        ["", "approve", "approve x", "maybe x y", "approve x y z"]
            .map(|text| decide(&rig, ctx, &text.split_whitespace().collect::<Vec<_>>()).0)
    });

    assert_eq!(got, [1, 1, 1, 1, 1]);
}
