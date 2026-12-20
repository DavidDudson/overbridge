//! The panel-to-panel inference against what the TypeScript CLI computed over the same records: `tests/golden/review-infer.json`.

use std::path::Path;

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::infer::{
    Current, Pending, Span, changed_ranges, infer_outcomes, open_ids, pending_findings,
    previous_panel,
};

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review-infer.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().expect("list")
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect("text")
}

fn ranges_json(ranges: &[(String, Vec<Span>)]) -> Value {
    Value::Array(
        ranges
            .iter()
            .map(|(name, spans)| {
                json!([
                    name,
                    spans
                        .iter()
                        .map(|span| json!({ "start": span.start, "end": span.end }))
                        .collect::<Vec<_>>()
                ])
            })
            .collect(),
    )
}

fn pending_of(value: &Value) -> Vec<Pending> {
    list(value, "pending")
        .iter()
        .map(|one| Pending {
            id: text(one, "id").to_owned(),
            file: text(one, "file").to_owned(),
            line: one["line"].as_i64(),
        })
        .collect()
}

#[test]
fn diffs_give_the_ranges_typescript_read() {
    let golden = golden();

    for case in list(&golden, "ranges") {
        assert_eq!(
            ranges_json(&changed_ranges(text(case, "diff"))),
            case["ranges"],
            "{}",
            text(case, "name")
        );
    }
}

#[test]
fn the_previous_panel_is_the_one_typescript_picked() {
    let golden = golden();
    let now = golden["now"].as_u64().expect("now");

    for case in list(&golden, "previous") {
        let current = &case["current"];
        let found = previous_panel(
            list(case, "records"),
            &Current {
                run: text(current, "run"),
                tree: text(current, "tree"),
                repo: current["repo"].as_str(),
                branch: current["branch"].as_str(),
            },
            now,
        );

        assert_eq!(
            found.and_then(|one| one["run"].as_str()),
            case["run"].as_str(),
            "{}",
            text(case, "name")
        );
    }
}

#[test]
fn undecided_change_requests_are_the_ones_typescript_listed() {
    let golden = golden();

    for case in list(&golden, "pending") {
        let panel = &case["panel"];
        let found = pending_findings(panel, list(case, "records"));
        let expected = pending_of(case);

        assert_eq!(found, expected, "{}", text(case, "name"));
        assert_eq!(
            open_ids(panel).into_iter().collect::<Vec<_>>(),
            list(case, "open")
                .iter()
                .map(|id| id.as_str().expect("id"))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>(),
            "{}",
            text(case, "name")
        );
    }
}

#[test]
fn lines_near_a_change_are_fixed_and_the_rest_skipped() {
    let golden = golden();

    for case in list(&golden, "infer") {
        let (fixed, skipped) =
            infer_outcomes(&pending_of(case), &changed_ranges(text(case, "diff")));

        assert_eq!(json!(fixed), case["fixed"], "{}", text(case, "name"));
        assert_eq!(json!(skipped), case["skipped"], "{}", text(case, "name"));
    }
}
