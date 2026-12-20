//! The denials view against what `src/perf-views.ts` drew for the same rows (`tests/golden/denials.json`, recorded from the TypeScript).

use ob_perf::{DENIAL_COLUMNS, DenialRow, ListCursor, ViewFrame, list_denials, render_denials};
use ob_table::SortState;
use pretty_assertions::assert_eq;
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
    now: i64,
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
    rows: Vec<DenialRow>,
    out: Vec<String>,
}

#[derive(Deserialize)]
struct Sort {
    column: String,
    desc: bool,
}

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/denials.json")).unwrap();

    for case in golden.cases {
        let sort = case.sort.as_ref().and_then(|sort| {
            DENIAL_COLUMNS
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
        let rows = list_denials(&case.rows, sort);

        assert_eq!(
            render_denials(&rows, cursor, &frame, golden.now),
            case.out,
            "{}",
            case.name
        );
    }
}
