//! The timeouts view against what `src/perf-timeouts.ts` drew for the same rows (`tests/golden/timeouts.json`, recorded from the TypeScript).

use std::collections::HashMap;

use ob_perf::{ListCursor, TIMEOUT_COLUMNS, TimeoutRow, ViewFrame, list_timeouts, render_timeouts};
use ob_table::SortState;
use pretty_assertions::assert_eq;
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
    now: i64,
    suggestions: HashMap<String, String>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    sort: Option<Sort>,
    selected: usize,
    offset: usize,
    height: usize,
    width: usize,
    #[serde(rename = "windowLabel")]
    window_label: String,
    message: Option<String>,
    rows: Vec<TimeoutRow>,
    out: Vec<String>,
}

#[derive(Deserialize)]
struct Sort {
    column: String,
    desc: bool,
}

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/timeouts.json")).unwrap();

    for case in golden.cases {
        let sort = case.sort.as_ref().and_then(|sort| {
            TIMEOUT_COLUMNS
                .iter()
                .find(|column| column.id == sort.column)
                .map(|column| SortState {
                    column: column.id,
                    desc: sort.desc,
                })
        });
        let message = case.message.unwrap_or_default();
        let frame = ViewFrame {
            height: case.height,
            width: case.width,
            window_label: &case.window_label,
            sort,
            message: &message,
        };
        let cursor = ListCursor {
            selected: case.selected,
            offset: case.offset,
        };
        let suggest = |row: &TimeoutRow| {
            golden
                .suggestions
                .get(&row.command)
                .cloned()
                .unwrap_or_default()
        };

        assert_eq!(
            render_timeouts(
                &list_timeouts(&case.rows, sort),
                cursor,
                &frame,
                suggest,
                golden.now
            ),
            case.out,
            "{}",
            case.name
        );
    }
}
