//! `tests/golden/requests-pane.json` holds what the pane draws and decides for each case.

use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

use ob_pane::{Pane as _, Size};
use ob_termtext::Paste;

use super::{
    Action, Forwarded, Inbox, Model, Scope, Verdict, answered, detail_fits, reload, render, step,
};
use crate::reply::Facts;
use crate::run::testkit::{clock, finished, rig, store, with_runner};
use crate::store::{Record, parse_record};

const GOLDEN: &str = include_str!("../../tests/golden/requests-pane.json");

fn text(case: &Value, key: &str) -> String {
    case.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn number(case: &Value, key: &str) -> i64 {
    case.get(key).and_then(Value::as_i64).unwrap_or_default()
}

fn size(case: &Value, key: &str) -> usize {
    usize::try_from(number(case, key)).unwrap_or_default()
}

fn records(case: &Value) -> Vec<Record> {
    case.get("records")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |all| {
            all.iter().filter_map(parse_record).collect()
        })
}

fn as_json(action: &Action) -> Value {
    match action {
        Action::Approve { scope, id, digest } => json!({
            "kind": "approve",
            "scope": if *scope == Scope::Once { "once" } else { "workspace" },
            "id": id,
            "digest": digest,
        }),
        Action::Deny { id, digest } => json!({ "kind": "deny", "id": id, "digest": digest }),
    }
}

fn press_keys(
    model: &mut Model,
    case: &Value,
    (now, height, width): (i64, usize, usize),
) -> Option<Action> {
    let mut asked = None;

    for key in case["keys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        model.fits = Some(detail_fits(model, now, height, width));
        asked = step(model, key);
    }

    asked
}

#[test]
fn every_case_draws_and_decides_as_typescript_did() {
    let cases: Vec<Value> = serde_json::from_str(GOLDEN).unwrap_or_default();

    assert_eq!(cases.len(), 21);

    for case in &cases {
        let name = text(case, "name");
        let (now, height, width) = (
            number(case, "now"),
            size(case, "height"),
            size(case, "width"),
        );
        let all = records(case);

        assert_eq!(
            all.len(),
            case["records"].as_array().map_or(0, Vec::len),
            "{name}: every record parses"
        );

        let mut model = reload(Model::default(), &all, now);
        let asked = press_keys(&mut model, case, (now, height, width));

        let want_act = case.get("act").cloned().unwrap_or(Value::Null);

        assert_eq!(
            asked.as_ref().map_or(Value::Null, as_json),
            want_act,
            "{name}: action"
        );
        assert_eq!(model.notice, text(case, "notice"), "{name}: notice");
        assert_eq!(
            i64::try_from(model.selected).unwrap_or(-1),
            number(case, "selected"),
            "{name}: selected"
        );
        assert_eq!(
            model
                .pending
                .as_ref()
                .map_or_else(String::new, |pending| pending.prompt.clone()),
            text(case, "pending"),
            "{name}: prompt"
        );
        assert_eq!(
            detail_fits(&model, now, height, width),
            case["fits"].as_bool().unwrap_or_default(),
            "{name}: fits"
        );

        let want: Vec<String> = case["frame"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();

        assert_eq!(render(&model, now, height, width), want, "{name}: frame");
    }
}

#[test]
fn a_reload_keeps_the_cursor_on_the_same_request_and_drops_a_changed_decision() {
    let case: Vec<Value> = serde_json::from_str(GOLDEN).unwrap_or_default();
    let cursor = case
        .iter()
        .find(|found| text(found, "name") == "cursor")
        .cloned()
        .unwrap_or_default();
    let all = records(&cursor);
    let now = number(&cursor, "now");
    let mut model = reload(Model::default(), &all, now);

    step(&mut model, "j");

    let kept = reload(model.clone(), all.get(1..).unwrap_or_default(), now);

    assert_eq!(kept.selected, 0);
    assert_eq!(
        kept.rows.get(kept.selected).map(|record| record.id.clone()),
        model.rows.get(1).map(|record| record.id.clone())
    );

    step(&mut model, "A");

    let mut changed = all;

    if let Some(first) = changed
        .iter_mut()
        .find(|record| model.rows.get(1).is_some_and(|row| row.id == record.id))
    {
        first.digest = "f".repeat(64);
    }

    assert_eq!(reload(model, &changed, now).pending, None);
}

#[test]
fn the_daemons_answer_is_worded_for_the_decision() {
    let cases = [
        (
            Verdict::Once,
            true,
            false,
            "running in the server. The output goes to the agent",
        ),
        (
            Verdict::Workspace,
            true,
            true,
            "approved once: the agent's tool call goes ahead",
        ),
        (Verdict::Once, false, false, "failed: changed since shown"),
        (
            Verdict::Deny,
            false,
            false,
            "not denied: changed since shown",
        ),
        (
            Verdict::Deny,
            true,
            true,
            "denied. The agent is told to continue with other work",
        ),
    ];

    for (verdict, ok, permission, want) in cases {
        assert_eq!(
            answered(
                verdict,
                permission,
                if ok {
                    Ok(&())
                } else {
                    Err("changed since shown\nmore")
                }
            ),
            want
        );
    }
}

/// What the pane was asked to run after reading `reads` from the terminal.
fn asked_after(reads: &[&[u8]]) -> Option<Action> {
    let rig = rig();

    store(&rig, |_| {});

    with_runner(&rig, &finished(Some(0), ""), |ctx| {
        let sleep = |_: i64| {};
        let facts = Facts {
            meta: &rig.meta,
            ws: None,
            now: &clock,
            sleep: &sleep,
            enabled: true,
            under_agent: false,
            admin: false,
            confirm: None,
            runner: ctx,
        };
        let forward = |_: &str, _: &str, _: Verdict| Forwarded::Unreachable;
        let mut inbox = Inbox {
            facts: &facts,
            forward: &forward,
            model: Model::default(),
            asked: None,
        };
        let size = Size {
            height: 40,
            width: 200,
        };

        // without the opt-in the loop never turns bracketed paste on
        assert!(inbox.drops_pastes());

        let mut paste = Paste::default();

        inbox.tick();
        for bytes in reads {
            let (inputs, next) = ob_pane::decode_typed(&paste, bytes);

            paste = next;
            for input in inputs {
                inbox.on_input(&input, size);
            }
        }

        inbox.asked
    })
}

#[rstest]
#[case::typed_keys_still_decide(&[b"A".as_slice(), b"\x1b[200~n\x1b[201~", b"y"], true)]
#[case::approve_once(&[b"A".as_slice(), b"\x1b[200~y\x1b[201~"], false)]
#[case::approve_for_the_workspace(&[b"w".as_slice(), b"\x1b[200~y\x1b[201~"], false)]
#[case::deny(&[b"d".as_slice(), b"\x1b[200~y\x1b[201~"], false)]
#[case::arm_and_confirm_in_one_paste(&[b"\x1b[200~A".as_slice(), b"y\x1b[201~"], false)]
#[case::start_marker_cut(&[b"A".as_slice(), b"\x1b[20", b"0~y\x1b[201~"], false)]
fn a_paste_never_decides_a_request(#[case] reads: &[&[u8]], #[case] decides: bool) {
    assert_eq!(asked_after(reads).is_some(), decides);
}
