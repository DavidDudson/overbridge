//! Buttons, frames, paint and presses against what the TypeScript produced for six workspaces at four widths.

use std::collections::BTreeMap;

use ob_termtext::Color;
use ob_top_cmd::{
    Act, Action, Button, PrChange, Side, Snapshot, activate, apply_optimistic, button_url, buttons,
    hit, layout_top, open_target, paint_top, press_cleanup, top_rows_needed,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn color_name(color: Option<Color>) -> Value {
    json!(color.map(|hue| match hue {
        Color::Red => "red",
        Color::Green => "green",
        Color::Yellow => "yellow",
        Color::Blue => "blue",
        Color::Purple => "purple",
        Color::Cyan => "cyan",
        Color::Grey => "grey",
    }))
}

fn call_of(act: &Act, snap: &Snapshot) -> Value {
    match act {
        Act::Open(url) => json!({"open": url}),
        Act::Spawn(cmd) => json!({"spawn": cmd}),
        Act::Start(at) => json!({"start": snap.apps.get(*at).map(|app| app.id.clone())}),
        Act::Stop(at) => json!({"stop": snap.apps.get(*at).map(|app| app.id.clone())}),
        Act::Pane(pane) => json!({"pane": pane.name()}),
        Act::Cleanup => json!({"cleanup": true}),
        Act::Ready { pr, ready } => json!({"ready": [pr.number, ready]}),
        Act::Merge(pr) => json!({"merge": pr.number}),
        Act::Run(at) => json!({"run": snap.custom.get(*at).map(|custom| custom.id.clone())}),
        Act::Back => json!({"back": true}),
    }
}

fn button_json(button: &Button, snap: &Snapshot) -> Value {
    let calls: Vec<Value> = activate(button, snap)
        .iter()
        .map(|act| call_of(act, snap))
        .collect();

    json!({
        "label": button.label,
        "key": button.key.map(String::from),
        "color": color_name(button.color),
        "side": if button.side == Side::Left { "left" } else { "right" },
        "prRow": button.pr_row,
        "itemRow": button.item_row,
        "kind": button.action.kind(),
        "calls": calls,
        "open": open_target(button, snap),
    })
}

fn frame_json(snap: &Snapshot, width: usize, height: usize, cursor: usize) -> Value {
    let list = buttons(snap);
    let frame = layout_top(snap, width, height);
    let placed: Vec<Value> = frame
        .placed
        .iter()
        .map(|item| {
            let button = list.get(item.button);

            json!({
                "label": button.map(|found| found.label.clone()),
                "key": button.and_then(|found| found.key).map(String::from),
                "row": item.row,
                "col": item.col,
                "width": item.width,
            })
        })
        .collect();
    let rules: Vec<Value> = frame
        .rules
        .iter()
        .map(|rule| json!({"row": rule.row, "text": rule.text}))
        .collect();
    let hits: Vec<Option<usize>> = frame
        .placed
        .iter()
        .map(|item| hit(&frame, item.col, item.row))
        .collect();

    json!({
        "width": width,
        "height": height,
        "cursor": cursor,
        "rows": frame.rows,
        "title": frame.title,
        "message": frame.message,
        "placed": placed,
        "rules": rules,
        "paint": paint_top(&frame, &list, cursor),
        "needed": top_rows_needed(snap, width),
        "hits": hits,
    })
}

fn number_of(value: &Value, key: &str) -> usize {
    value[key]
        .as_u64()
        .and_then(|found| usize::try_from(found).ok())
        .unwrap_or(0)
}

#[test]
fn builds_each_button_as_the_typescript_does() {
    let golden: Value =
        serde_json::from_str(include_str!("golden/top.json")).expect("golden parses");

    for case in golden["cases"].as_array().expect("cases") {
        let snap: Snapshot =
            serde_json::from_value(case["snapshot"].clone()).expect("snapshot parses");
        let got: Vec<Value> = buttons(&snap)
            .iter()
            .map(|button| button_json(button, &snap))
            .collect();

        assert_eq!(Value::Array(got), case["buttons"], "{}", case["name"]);
    }
}

#[test]
fn lays_out_and_paints_each_width_as_the_typescript_does() {
    let golden: Value =
        serde_json::from_str(include_str!("golden/top.json")).expect("golden parses");

    for case in golden["cases"].as_array().expect("cases") {
        let snap: Snapshot =
            serde_json::from_value(case["snapshot"].clone()).expect("snapshot parses");

        for expected in case["widths"].as_array().expect("widths") {
            let got = frame_json(
                &snap,
                number_of(expected, "width"),
                number_of(expected, "height"),
                number_of(expected, "cursor"),
            );

            assert_eq!(&got, expected, "{} at {}", case["name"], expected["width"]);
        }
    }
}

#[test]
fn fills_button_urls_with_encoded_values() {
    let golden: Value =
        serde_json::from_str(include_str!("golden/top.json")).expect("golden parses");
    let env: BTreeMap<String, String> =
        serde_json::from_value(golden["env"].clone()).expect("env parses");

    for pair in golden["urls"].as_array().expect("urls") {
        let template = pair[0].as_str().expect("template");

        assert_eq!(json!(button_url(template, &env)), pair[1], "{template}");
    }
}

#[test]
fn shows_a_press_before_the_refetch_confirms_it() {
    let golden: Value =
        serde_json::from_str(include_str!("golden/top.json")).expect("golden parses");
    let snap: Snapshot =
        serde_json::from_value(golden["cases"][0]["snapshot"].clone()).expect("snapshot parses");
    let targets: Vec<_> = snap
        .links
        .iter()
        .filter_map(|link| link.pr.as_ref())
        .map(ob_top_cmd::Pr::target)
        .collect();
    let show = |next: &Snapshot| -> Value {
        Value::Array(
            next.links
                .iter()
                .map(|link| {
                    json!([
                        link.status
                            .map(|status| format!("{status:?}").to_lowercase()),
                        link.pr.as_ref().map(|pr| pr.draft)
                    ])
                })
                .collect(),
        )
    };
    let cases = [
        ("ready", 1, Some(true)),
        ("draft", 2, Some(false)),
        ("merge", 3, None),
        ("single", 4, None),
    ];

    for (name, at, ready) in cases {
        let pr = targets.get(at).expect("pr exists").clone();
        let change = ready.map_or_else(
            || PrChange::Merge { pr: pr.clone() },
            |ready| PrChange::Ready {
                pr: pr.clone(),
                ready,
            },
        );

        assert_eq!(
            show(&apply_optimistic(&snap, &change)),
            golden["optimistic"][name],
            "{name}"
        );
    }
}

#[test]
fn arms_cleanup_then_confirms_within_five_seconds() {
    let arm = press_cleanup(None, 1_000);

    assert_eq!((arm.confirmed, arm.armed_at), (false, Some(1_000)));

    let confirm = press_cleanup(arm.armed_at, 6_000);

    assert_eq!((confirm.confirmed, confirm.armed_at), (true, None));

    let late = press_cleanup(arm.armed_at, 6_001);

    assert_eq!((late.confirmed, late.armed_at), (false, Some(6_001)));
}

#[test]
fn names_every_action_kind() {
    let kinds = [
        Action::Cleanup.kind(),
        Action::Back.kind(),
        Action::Link(String::new()).kind(),
    ];

    assert_eq!(kinds, ["cleanup", "back", "link"]);
}
