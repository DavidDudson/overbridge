//! Byte-for-byte parity with the TypeScript focused diff: `tests/golden/cases.json` was written from the TS
//! implementation and is frozen: edit it by hand.

use std::collections::{HashMap, HashSet};

use ob_diff::{
    FileFacts, FocusOptions, Noise, SideRow, SideText, Token, analyze, focused_diff, focused_stats,
    parse_diff, side_rows,
};
use pretty_assertions::assert_eq;
use serde_json::Value;

const CASES: &str = include_str!("golden/cases.json");

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

fn lines(value: Option<&Value>) -> HashSet<usize> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .filter_map(|num| usize::try_from(num).ok())
        .collect()
}

fn tokens(value: Option<&Value>) -> Option<HashMap<usize, Vec<Token>>> {
    let map = value?.as_object()?;

    Some(
        map.iter()
            .filter_map(|(key, ts)| {
                let toks = ts
                    .as_array()?
                    .iter()
                    .map(|tok| Token {
                        text: tok["text"].as_str().unwrap_or_default().to_owned(),
                        kind: tok["kind"].as_str().unwrap_or_default().to_owned(),
                    })
                    .collect();

                Some((key.parse().ok()?, toks))
            })
            .collect(),
    )
}

fn options(value: &Value) -> FocusOptions {
    FocusOptions {
        keep: strings(value.get("keep"))
            .iter()
            .filter_map(|key| Noise::parse(key))
            .collect(),
        facts: value
            .get("facts")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(path, file)| {
                let facts = FileFacts {
                    old_changed: lines(file.get("oldChanged")),
                    new_changed: lines(file.get("newChanged")),
                    old_comment: lines(file.get("oldComment")),
                    new_comment: lines(file.get("newComment")),
                    old_tokens: tokens(file.get("oldTokens")),
                    new_tokens: tokens(file.get("newTokens")),
                };

                (path.clone(), facts)
            })
            .collect(),
        generated: strings(value.get("generated")),
        max_whole_file_lines: value
            .get("maxWholeFileLines")
            .and_then(Value::as_u64)
            .and_then(|num| usize::try_from(num).ok()),
        context: value
            .get("context")
            .and_then(Value::as_u64)
            .and_then(|num| usize::try_from(num).ok()),
        hide_imports: value
            .get("hideImports")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

fn side(value: Option<&Value>, flag: &str) -> Option<SideText> {
    let value = value?;

    Some(SideText {
        text: value["text"].as_str().unwrap_or_default().to_owned(),
        changed: value[flag].as_bool().unwrap_or(false),
    })
}

fn expected_rows(value: &Value) -> Vec<SideRow> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            row.get("note").and_then(Value::as_str).map_or_else(
                || SideRow::Pair {
                    left: side(row.get("left"), "removed"),
                    right: side(row.get("right"), "added"),
                },
                |num| SideRow::Note(num.to_owned()),
            )
        })
        .collect()
}

#[test]
fn matches_typescript_on_every_case() {
    let cases: Value = serde_json::from_str(CASES).expect("cases.json parses");
    let cases = cases.as_array().expect("cases is an array");

    assert!(
        cases.len() > 80,
        "the corpus shrank to {} cases",
        cases.len()
    );

    for case in cases {
        let name = case["name"].as_str().unwrap_or("?");
        let diff = case["diff"].as_str().unwrap_or_default();
        let opts = options(&case["options"]);

        assert_eq!(
            focused_diff(diff, &opts).expect("renders"),
            case["focused"].as_str().unwrap_or_default(),
            "focused output of {name}"
        );
        assert_eq!(
            focused_stats(diff, &opts).expect("counts"),
            case["stats"].as_str().unwrap_or_default(),
            "stats of {name}"
        );

        let files = analyze(&parse_diff(diff).expect("parses"), &opts).expect("analyzes");
        let want = case["rows"].as_array().expect("rows is an array");

        assert_eq!(files.len(), want.len(), "file count of {name}");

        for (file, want_file) in files.iter().zip(want) {
            let got = side_rows(
                file,
                opts.max_whole_file_lines.unwrap_or(20),
                opts.context.unwrap_or(2),
            )
            .expect("side rows");

            assert_eq!(
                got,
                expected_rows(want_file),
                "side rows of {} in {name}",
                file.path
            );
        }
    }
}

#[test]
fn a_path_with_a_space_has_no_trailing_tab() {
    let diff = "diff --git a/my notes.ts b/my notes.ts\n--- a/my notes.ts\t\n+++ b/my notes.ts\t\n@@ -1 +1 @@\n-a\n+b\n";
    let files = parse_diff(diff).expect("parses");

    assert_eq!(
        files
            .first()
            .map(|file| (file.old_path.as_str(), file.path.as_str())),
        Some(("my notes.ts", "my notes.ts"))
    );
}
