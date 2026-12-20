//! The usage view against what `src/perf-usage.ts` drew for the same rows (`tests/golden/usage.json`, recorded from the TypeScript).

use ob_perf::{LimitsView, USAGE_COLUMNS, UsageFrame, UsageRow, list_usage, render_usage};
use ob_table::SortState;
use pretty_assertions::assert_eq;
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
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
    #[serde(rename = "windowMs")]
    window_ms: Option<i64>,
    message: Option<String>,
    limits: Option<LimitsView>,
    rows: Vec<UsageRow>,
    out: Vec<String>,
}

#[derive(Deserialize)]
struct Sort {
    column: String,
    desc: bool,
}

const NOW: i64 = 1_700_000_000_000;

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/usage.json")).unwrap();

    for case in golden.cases {
        let sort = case.sort.as_ref().and_then(|sort| {
            USAGE_COLUMNS
                .iter()
                .find(|column| column.id == sort.column)
                .map(|column| SortState {
                    column: column.id,
                    desc: sort.desc,
                })
        });
        let message = case.message.unwrap_or_default();
        let frame = UsageFrame {
            selected: case.selected,
            offset: case.offset,
            height: case.height,
            width: case.width,
            window_label: &case.window_label,
            window_ms: case.window_ms,
            sort,
            message: &message,
            now: NOW,
            limits: case.limits.as_ref(),
        };

        assert_eq!(
            render_usage(&list_usage(&case.rows, sort), &frame),
            case.out,
            "{}",
            case.name
        );
    }
}
