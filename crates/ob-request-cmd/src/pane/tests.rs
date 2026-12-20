//! Parity: `tests/golden/requests-pane.json` holds what `requests-view.ts` drew and decided for each case (records, keys, size), recorded from the
//! TypeScript pane before it was removed.

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::{Action, Model, Scope, Verdict, answered, detail_fits, reload, render, step};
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
            "running in the daemon: the output goes to the agent",
        ),
        (
            Verdict::Workspace,
            true,
            true,
            "allowed once: the agent's tool call goes ahead",
        ),
        (Verdict::Once, false, false, "not run: changed since shown"),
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
            "declined: the agent is told to carry on with other work",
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
