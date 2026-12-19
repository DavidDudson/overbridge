//! The errors view against what `src/perf-errors.ts` drew for the same rows (`tests/golden/errors.json`, recorded from the TypeScript).

use ob_perf::{ERROR_COLUMNS, ErrorRow, ErrorsScreen, list_errors, render_errors};
use ob_table::SortState;
use pretty_assertions::assert_eq;
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
    now: i64,
    rows: Vec<ErrorRow>,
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
    rows: Option<Vec<ErrorRow>>,
    out: Vec<String>,
}

#[derive(Deserialize)]
struct Sort {
    column: String,
    desc: bool,
}

fn sort_of(sort: Option<&Sort>) -> Option<SortState> {
    sort.and_then(|sort| {
        ERROR_COLUMNS
            .iter()
            .find(|column| column.id == sort.column)
            .map(|column| SortState {
                column: column.id,
                desc: sort.desc,
            })
    })
}

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/errors.json")).unwrap();

    for case in golden.cases {
        let sort = sort_of(case.sort.as_ref());
        let rows = list_errors(case.rows.as_deref().unwrap_or(&golden.rows), sort);
        let message = case.message.unwrap_or_default();
        let screen = ErrorsScreen {
            selected: case.selected,
            offset: case.offset,
            height: case.height,
            width: case.width,
            window_label: &case.window_label,
            sort,
            message: &message,
            now: golden.now,
        };

        assert_eq!(render_errors(&rows, &screen), case.out, "{}", case.name);
    }
}
