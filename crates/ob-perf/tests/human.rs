//! The human view against what `src/perf-human.ts` drew for the same prompts (`tests/golden/human.json`, recorded from the TypeScript in UTC+5:30).

use ob_perf::{
    HUMAN_COLUMNS, HumanInput, HumanScreen, HumanStats, ListCursor, ViewFrame, list_human,
    render_human,
};
use ob_table::SortState;
use pretty_assertions::assert_eq;
use serde::Deserialize;

const OFFSET_MINUTES: i64 = 330;

#[derive(Deserialize)]
struct SortIn {
    column: String,
    desc: bool,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    query: String,
    searching: bool,
    sort: Option<SortIn>,
    selected: usize,
    offset: usize,
    height: usize,
    width: usize,
    message: Option<String>,
    stats: String,
    listed: Vec<i64>,
    out: Vec<String>,
}

#[derive(Deserialize)]
struct Golden {
    rows: Vec<HumanInput>,
    stats: HumanStats,
    #[serde(rename = "noMeasure")]
    no_measure: HumanStats,
    cases: Vec<Case>,
}

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/human.json")).unwrap();

    for case in &golden.cases {
        let sort = case.sort.as_ref().map(|input| SortState {
            column: HUMAN_COLUMNS
                .iter()
                .map(|col| col.id)
                .find(|id| *id == input.column)
                .unwrap_or("missing"),
            desc: input.desc,
        });
        let list = list_human(&golden.rows, &case.query, sort);
        let message = case.message.clone().unwrap_or_default();
        let frame = ViewFrame {
            height: case.height,
            width: case.width,
            window_label: "7d",
            sort,
            message: &message,
        };
        let stats = if case.stats == "none" {
            &golden.no_measure
        } else {
            &golden.stats
        };

        assert_eq!(
            list.iter().map(|row| row.at).collect::<Vec<_>>(),
            case.listed,
            "{} order",
            case.name
        );
        assert_eq!(
            render_human(
                &list,
                ListCursor {
                    selected: case.selected,
                    offset: case.offset,
                },
                &frame,
                HumanScreen {
                    query: &case.query,
                    searching: case.searching,
                    stats,
                    offset_minutes: OFFSET_MINUTES,
                },
            ),
            case.out,
            "{}",
            case.name
        );
    }
}
