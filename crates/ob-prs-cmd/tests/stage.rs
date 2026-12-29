use ob_prs_cmd::{PrAction, PrRow, actions_of, stage_of};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

#[test]
fn reads_each_row_as_the_typescript_does() {
    let golden: Value =
        serde_json::from_str(include_str!("golden/stage.json")).expect("golden parses");
    let cases = golden["cases"].as_array().expect("cases");

    for (at, case) in cases.iter().enumerate() {
        let row: PrRow = serde_json::from_value(case["row"].clone()).expect("row parses");
        let actions: Vec<&str> = actions_of(&row).into_iter().map(PrAction::name).collect();

        assert_eq!(
            json!(stage_of(&row).name()),
            case["stage"],
            "row {at}: stage"
        );
        assert_eq!(json!(actions), case["actions"], "row {at}: actions");
    }
}

#[test]
fn a_busy_workspace_still_keeps_auto_merge_off_while_changes_are_asked() {
    let row: PrRow = serde_json::from_value(json!({
        "repo": "acme/app", "number": 1, "title": "t", "url": "u", "author": "me",
        "draft": false, "updatedAt": "2026-12-01T00:00:00Z",
        "decision": "CHANGES_REQUESTED", "busy": true,
    }))
    .expect("row parses");

    assert_eq!(stage_of(&row).name(), "review");
    assert_eq!(actions_of(&row), []);
}
