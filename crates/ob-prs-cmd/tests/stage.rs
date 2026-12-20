//! Stage, next step, mergeability and actions against what `src/pr-stage.ts` said for 500 generated rows.

use ob_prs_cmd::{
    PrAction, PrRow, actions_of, mergeability, needs_me, next_of, sections_of, stage_of,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

#[test]
fn reads_each_row_as_the_typescript_does() {
    let golden: Value =
        serde_json::from_str(include_str!("golden/stage.json")).expect("golden parses");
    let cases = golden["cases"].as_array().expect("cases");

    for (at, case) in cases.iter().enumerate() {
        let row: PrRow = serde_json::from_value(case["row"].clone()).expect("row parses");
        let (ok, label) = mergeability(&row);
        let actions: Vec<&str> = actions_of(&row).into_iter().map(PrAction::name).collect();

        assert_eq!(
            json!(stage_of(&row).name()),
            case["stage"],
            "row {at}: stage"
        );
        assert_eq!(json!(next_of(&row)), case["next"], "row {at}: next");
        assert_eq!(json!(needs_me(&row)), case["mine"], "row {at}: mine");
        assert_eq!(json!(ok), case["mergeOk"], "row {at}: mergeable");
        assert_eq!(json!(label), case["mergeLabel"], "row {at}: merge label");
        assert_eq!(json!(actions), case["actions"], "row {at}: actions");
    }
}

#[test]
fn groups_rows_by_stage_in_list_order() {
    let golden: Value =
        serde_json::from_str(include_str!("golden/stage.json")).expect("golden parses");
    let rows: Vec<PrRow> = golden["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .map(|case| serde_json::from_value(case["row"].clone()).expect("row parses"))
        .collect();
    let sections: Vec<Value> = sections_of(&rows)
        .into_iter()
        .map(|(stage, found)| {
            let at: Vec<usize> = rows
                .iter()
                .enumerate()
                .filter(|(_, row)| found.contains(row))
                .map(|(at, _)| at)
                .collect();

            json!({"stage": stage.name(), "rows": at})
        })
        .collect();

    assert_eq!(Value::Array(sections), golden["sections"]);
}
