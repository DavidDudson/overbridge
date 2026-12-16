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

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect()
}

fn lines(v: Option<&Value>) -> HashSet<usize> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .filter_map(|n| usize::try_from(n).ok())
        .collect()
}

fn tokens(v: Option<&Value>) -> Option<HashMap<usize, Vec<Token>>> {
    let map = v?.as_object()?;

    Some(
        map.iter()
            .filter_map(|(k, ts)| {
                let toks = ts
                    .as_array()?
                    .iter()
                    .map(|t| Token {
                        text: t["text"].as_str().unwrap_or_default().to_owned(),
                        kind: t["kind"].as_str().unwrap_or_default().to_owned(),
                    })
                    .collect();

                Some((k.parse().ok()?, toks))
            })
            .collect(),
    )
}

fn options(v: &Value) -> FocusOptions {
    FocusOptions {
        keep: strings(v.get("keep"))
            .iter()
            .filter_map(|k| Noise::parse(k))
            .collect(),
        facts: v
            .get("facts")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(path, f)| {
                let facts = FileFacts {
                    old_changed: lines(f.get("oldChanged")),
                    new_changed: lines(f.get("newChanged")),
                    old_comment: lines(f.get("oldComment")),
                    new_comment: lines(f.get("newComment")),
                    old_tokens: tokens(f.get("oldTokens")),
                    new_tokens: tokens(f.get("newTokens")),
                };

                (path.clone(), facts)
            })
            .collect(),
        generated: strings(v.get("generated")),
        max_whole_file_lines: v
            .get("maxWholeFileLines")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok()),
        context: v
            .get("context")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok()),
        hide_imports: v
            .get("hideImports")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

fn side(v: Option<&Value>, flag: &str) -> Option<SideText> {
    let v = v?;

    Some(SideText {
        text: v["text"].as_str().unwrap_or_default().to_owned(),
        changed: v[flag].as_bool().unwrap_or(false),
    })
}

fn expected_rows(v: &Value) -> Vec<SideRow> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|r| match r.get("note").and_then(Value::as_str) {
            Some(n) => SideRow::Note(n.to_owned()),
            None => SideRow::Pair {
                left: side(r.get("left"), "removed"),
                right: side(r.get("right"), "added"),
            },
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

        for (f, w) in files.iter().zip(want) {
            let got = side_rows(
                f,
                opts.max_whole_file_lines.unwrap_or(20),
                opts.context.unwrap_or(2),
            )
            .expect("side rows");

            assert_eq!(got, expected_rows(w), "side rows of {} in {name}", f.path);
        }
    }
}
