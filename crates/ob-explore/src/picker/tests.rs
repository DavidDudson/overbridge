//! Parity: `tests/golden/picker.json` holds what `renderPicker`, `pickerHit` and `pickerOffset` of `src/explore.ts` returned for each case, recorded
//! from the TypeScript before it was removed.

use std::collections::HashSet;

use pretty_assertions::assert_eq;
use serde_json::Value;

use super::{View, hit, offset, render};

const GOLDEN: &str = include_str!("../../tests/golden/picker.json");

fn texts(case: &Value, key: &str) -> Vec<String> {
    case.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|item| item.as_str().unwrap_or_default().to_owned())
        .collect()
}

fn size(case: &Value, key: &str) -> usize {
    case.get(key)
        .and_then(Value::as_u64)
        .and_then(|number| usize::try_from(number).ok())
        .unwrap_or_default()
}

#[test]
fn every_case_draws_and_hits_as_typescript_did() {
    let cases: Vec<Value> = GOLDEN
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();

    assert_eq!(cases.len(), 8);

    for (index, case) in cases.iter().enumerate() {
        let repos = texts(case, "repos");
        let checked: HashSet<String> = texts(case, "checked").into_iter().collect();
        let (selected, width, height) = (
            size(case, "selected"),
            size(case, "width"),
            size(case, "height"),
        );
        let open = case.get("open").and_then(Value::as_str);
        let message = case.get("message").and_then(Value::as_str);
        let view = View {
            repos: &repos,
            selected,
            checked_out: &checked,
            open,
            width,
            height,
            message,
        };

        assert_eq!(render(&view), texts(case, "lines"), "case {index}: lines");
        assert_eq!(
            offset(selected, repos.len(), height),
            size(case, "offset"),
            "case {index}: offset"
        );

        let hits: Vec<Option<&str>> = (0..height)
            .map(|row| {
                hit(row, repos.len(), selected, height)
                    .and_then(|at| repos.get(at))
                    .map(String::as_str)
            })
            .collect();
        let want: Vec<Option<&str>> = case
            .get("hits")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(Value::as_str)
            .collect();

        assert_eq!(hits, want, "case {index}: hits");
    }
}
