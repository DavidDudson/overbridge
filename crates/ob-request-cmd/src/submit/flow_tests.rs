use std::cell::Cell;
use std::fs;

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::{hand_over, submit};
use crate::reply::Facts;
use crate::run::testkit::{ID, NOW, Rig, finished, lines, rig, strings, with_allowed, with_runner};
use crate::run::{Decision, RunCtx};
use crate::store::{Status, add_grant, read_request};
use ob_request::argv_key;

/// As workspace w1 or none; the clock moves only when it waits.
fn ask(rig: &Rig, ctx: &RunCtx<'_>, ws: Option<&str>, args: &[&str]) -> Option<(i32, String)> {
    let clock = Cell::new(NOW);
    let now = || clock.get();
    let sleep = |ms: i64| clock.set(clock.get().saturating_add(ms));
    let facts = Facts {
        meta: &rig.meta,
        ws,
        now: &now,
        sleep: &sleep,
        enabled: true,
        under_agent: true,
        admin: false,
        confirm: None,
        runner: ctx,
    };

    submit(&strings(args), &facts)
        .ok()
        .map(|reply| (reply.code, reply.text))
}

fn origin(rig: &Rig, taint: &[&str]) {
    let dir = rig.meta.join("agent");

    fs::create_dir_all(&dir).expect("agent dir");
    fs::write(
        dir.join("w1.origin.json"),
        json!({"turn": "t1", "taint": taint, "startedAt": 1, "session": "s1"}).to_string(),
    )
    .expect("origin file");
}

fn audit_events(rig: &Rig) -> Vec<Value> {
    lines(&rig.meta.join("requests/audit.jsonl"))
}

#[test]
fn a_submit_outside_a_workspace_is_refused() {
    let rig = rig();
    let reply = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        ask(&rig, ctx, None, &["--why", "x", "--", "tool"])
    });

    assert_eq!(
        reply,
        Some((
            77,
            "overbridge request: run this from a workspace".to_owned()
        ))
    );
}

#[test]
fn a_folder_outside_the_workspace_is_refused() {
    let rig = rig();
    let reply = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        ask(
            &rig,
            ctx,
            Some("w1"),
            &["--why", "x", "--cwd", "/", "--", "tool"],
        )
    });

    assert_eq!(
        reply,
        Some((
            77,
            "overbridge request: / is not inside workspace w1".to_owned()
        ))
    );
}

#[test]
fn a_program_off_the_safe_path_is_rejected_and_audited() {
    let rig = rig();
    let reply = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        ask(&rig, ctx, Some("w1"), &["--why", "x", "--", "nothere"])
    });

    assert_eq!(
        reply,
        Some((77, "overbridge request: refused, this can never be requested: nothere is not an executable on a safe PATH".to_owned()))
    );
    assert_eq!(
        audit_events(&rig),
        vec![json!({
            "at": NOW, "event": "rejected", "id": "-", "ws": "w1", "program": "nothere",
            "argvKey": argv_key(&strings(&["nothere"])),
            "reason": "nothere is not an executable on a safe PATH",
        })]
    );
}

#[test]
fn with_no_hook_record_a_request_is_tainted_and_waits_for_the_user() {
    let rig = rig();
    let reply = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        ask(
            &rig,
            ctx,
            Some("w1"),
            &["--why", "build it", "--no-wait", "--", "tool", "go"],
        )
    });
    let stored = read_request(&rig.meta, ID).expect("stored");

    assert_eq!(
        reply,
        Some((
            75,
            format!("[request 0e1bb590: pending. Check again with: overbridge request wait {ID}]")
        ))
    );
    assert_eq!(
        (
            stored.tainted,
            stored.taint,
            stored.why,
            rig.calls.borrow().len()
        ),
        (
            true,
            strings(&["no hook record of this turn, so it is treated as tainted"]),
            "build it".to_owned(),
            0
        )
    );
}

#[test]
fn a_wait_ends_when_the_time_is_up_and_says_pending() {
    let rig = rig();
    let reply = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        ask(
            &rig,
            ctx,
            Some("w1"),
            &["--why", "x", "--wait", "2", "--", "tool"],
        )
    });

    assert_eq!(reply.map(|found| found.0), Some(75));
}

#[test]
fn a_workspace_grant_runs_an_untainted_request_at_once() {
    let rig = rig();
    origin(&rig, &[]);
    let cwd = rig.root.join("w1/repo").to_string_lossy().into_owned();

    add_grant(
        &rig.meta,
        ("w1", &argv_key(&strings(&["tool", "go"])), &cwd),
        3_600_000,
        NOW,
    )
    .expect("grant");
    let reply = with_runner(&rig, &finished(Some(0), "built\n"), |ctx| {
        ask(&rig, ctx, Some("w1"), &["--why", "x", "--", "tool", "go"])
    });
    let events: Vec<String> = audit_events(&rig)
        .iter()
        .map(|line| line["event"].as_str().expect("event").to_owned())
        .collect();

    assert_eq!(
        reply,
        Some((
            0,
            "built\n[request 0e1bb590: done, exit 0, 7 ms]".to_owned()
        ))
    );
    assert_eq!(events, strings(&["created", "running", "done"]));
}

#[test]
fn a_tainted_turn_never_runs_even_with_a_grant() {
    let rig = rig();
    origin(&rig, &["web page"]);
    let cwd = rig.root.join("w1/repo").to_string_lossy().into_owned();

    add_grant(
        &rig.meta,
        ("w1", &argv_key(&strings(&["tool"])), &cwd),
        3_600_000,
        NOW,
    )
    .expect("grant");
    let reply = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        ask(
            &rig,
            ctx,
            Some("w1"),
            &["--why", "x", "--no-wait", "--", "tool"],
        )
    });

    assert_eq!(
        (reply.map(|found| found.0), rig.calls.borrow().len()),
        (Some(75), 0)
    );
}

#[test]
fn an_allowed_argv_runs_at_once_on_an_untainted_turn() {
    let rig = rig();
    origin(&rig, &[]);
    let allow = vec![strings(&["tool", "go"])];
    let reply = with_allowed(&rig, &finished(Some(3), "oops\n"), &allow, |ctx| {
        ask(&rig, ctx, Some("w1"), &["--why", "x", "--", "tool", "go"])
    });
    let started = audit_events(&rig)
        .into_iter()
        .find(|line| line["event"] == "running")
        .expect("running line");

    assert_eq!(
        reply,
        Some((
            3,
            "oops\n[request 0e1bb590: failed, exit 3, 7 ms]".to_owned()
        ))
    );
    assert_eq!(started["decision"], "allowed");
}

/// `for-you`, with the user approving at the first wait, as their panel would.
fn hand(rig: &Rig, ctx: &RunCtx<'_>, args: &[&str], answer: &dyn Fn(&str)) -> (i32, String) {
    let clock = Cell::new(NOW);
    let now = || clock.get();
    let sleep = |ms: i64| {
        clock.set(clock.get().saturating_add(ms));

        if let Some(found) = read_request(&rig.meta, ID) {
            answer(&found.digest);
        }
    };
    let facts = Facts {
        meta: &rig.meta,
        ws: Some("w1"),
        now: &now,
        sleep: &sleep,
        enabled: true,
        under_agent: true,
        admin: false,
        confirm: None,
        runner: ctx,
    };
    let reply = hand_over(&strings(args), &facts).expect("a reply");

    (reply.code, reply.text)
}

#[test]
fn a_handed_command_skips_allow_and_waits_until_the_user_runs_it() {
    let rig = rig();
    origin(&rig, &[]);
    let allow = vec![strings(&["tool", "go"])];
    let reply = with_allowed(&rig, &finished(Some(0), "signed in\n"), &allow, |ctx| {
        let answer = |digest: &str| {
            drop(crate::run::approve(
                ID,
                Decision::Once,
                digest,
                ctx,
                &|| NOW,
            ));
        };

        hand(
            &rig,
            ctx,
            &[
                "--why",
                "x",
                "--why-you",
                "needs a browser",
                "--",
                "tool",
                "go",
            ],
            &answer,
        )
    });

    assert_eq!(
        reply,
        (
            0,
            "signed in\n[request 0e1bb590: done, exit 0, 7 ms]".to_owned()
        )
    );
}

#[test]
fn a_handed_command_nobody_answers_ends_when_it_expires() {
    let rig = rig();
    let reply = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        hand(
            &rig,
            ctx,
            &["--why", "x", "--why-you", "y", "--", "tool"],
            &|_| {},
        )
    });

    assert_eq!((reply.0, rig.calls.borrow().len()), (76, 0));
}

#[test]
fn a_handed_sudo_command_is_shown_and_never_run() {
    let rig = rig();
    let sudo = rig.bin.join("sudo");

    fs::write(&sudo, "#!/bin/sh\n").expect("sudo");
    fs::set_permissions(&sudo, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("executable");
    let reply = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        hand(
            &rig,
            ctx,
            &["--why", "x", "--why-you", "y", "--", "sudo", "ls"],
            &|_| {},
        )
    });
    let status = read_request(&rig.meta, ID).map(|found| found.status);

    assert_eq!(
        (reply.0, status, rig.calls.borrow().len()),
        (77, Some(Status::Manual), 0)
    );
}

#[test]
fn why_you_is_for_the_handed_form_only() {
    let rig = rig();
    let reply = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        ask(
            &rig,
            ctx,
            Some("w1"),
            &["--why", "x", "--why-you", "y", "--", "tool"],
        )
    });

    assert_eq!((reply, read_request(&rig.meta, ID).is_none()), (None, true));
}

#[test]
fn a_sudo_command_is_stored_for_the_user_and_never_run() {
    let rig = rig();
    let sudo = rig.bin.join("sudo");

    fs::write(&sudo, "#!/bin/sh\n").expect("sudo");
    fs::set_permissions(&sudo, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("executable");
    origin(&rig, &[]);
    let reply = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        ask(&rig, ctx, Some("w1"), &["--why", "x", "--", "sudo", "ls"])
    });
    let stored = read_request(&rig.meta, ID).expect("stored");

    assert_eq!(
        reply,
        Some((77, "[request 0e1bb590: a sudo command never runs from a request. The user can run it in a terminal: \"sudo\" \"ls\"]".to_owned()))
    );
    assert_eq!(
        (stored.status, rig.calls.borrow().len()),
        (Status::Manual, 0)
    );
    assert!(!rig.meta.join("history").join("w1.jsonl").exists());
}
