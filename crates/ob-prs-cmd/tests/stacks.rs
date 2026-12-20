//! The stack folding of the PR lists against what `src/pr-stacks.ts` produced for the same rows.

use std::collections::BTreeSet;

use ob_prs_cmd::{
    PrRow, fold_stacks, own_row, own_rows, prs_in, stack_prefix, with_layers, without_layers,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn urls(rows: &[PrRow]) -> Vec<String> {
    rows.iter().map(|row| row.url.clone()).collect()
}

fn drawn(row: &PrRow) -> Value {
    let stack = row.stack.as_ref().map(|mark| {
        json!({
            "key": mark.key,
            "depth": mark.depth,
            "position": mark.position,
            "size": mark.size,
            "expanded": mark.expanded,
            "last": mark.last,
            "layers": mark.layers.as_ref().map(|layers| urls(layers)),
        })
    });

    json!({
        "url": row.url,
        "ci": row.ci,
        "mergeable": row.mergeable,
        "decision": row.decision,
        "humanThreads": row.human_threads,
        "botThreads": row.bot_threads,
        "failing": row.failing,
        "reviewRequested": row.review_requested,
        "updatedAt": row.updated_at,
        "prefix": stack_prefix(row),
        "own": own_row(row).url,
        "owns": own_rows(row).iter().map(|own| own.url.clone()).collect::<Vec<_>>(),
        "stack": stack,
    })
}

#[test]
fn folds_as_the_typescript_does() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("golden/stacks.json")).expect("golden parses");

    for case in cases {
        let rows: Vec<PrRow> = serde_json::from_value(case["rows"].clone()).expect("rows parse");
        let expanded: BTreeSet<String> =
            serde_json::from_value(case["expanded"].clone()).expect("expanded parses");
        let folded = fold_stacks(&rows, &expanded);
        let name = format!("{} expanded={}", case["name"], expanded.len());

        assert_eq!(
            Value::Array(folded.iter().map(drawn).collect()),
            case["folded"],
            "{name}: rows"
        );
        assert_eq!(json!(prs_in(&folded)), case["prsIn"], "{name}: count");
        assert_eq!(
            json!(urls(&without_layers(&folded))),
            case["without"],
            "{name}: without layers"
        );
        assert_eq!(
            json!(urls(&with_layers(&without_layers(&folded), &folded))),
            case["withLayers"],
            "{name}: with layers"
        );
    }
}
