//! The findings view against what `src/perf-findings.ts` drew for the same rows (`tests/golden/findings.json`, recorded from the TypeScript).

use ob_perf::{
    FINDING_COLUMNS, FindingRow, FindingsMatrix, FindingsMode, FindingsTotals, ListCursor,
    ViewFrame, list_findings, render_findings,
};
use ob_table::SortState;
use pretty_assertions::assert_eq;
use serde::Deserialize;

#[derive(Deserialize)]
struct Matrices {
    multi: FindingsMatrix,
    single: FindingsMatrix,
}

#[derive(Deserialize)]
struct Totals {
    total: i64,
    #[serde(rename = "crossSource")]
    cross_source: i64,
}

#[derive(Deserialize)]
struct SortIn {
    column: String,
    desc: bool,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    mode: String,
    sort: Option<SortIn>,
    view: String,
    selected: usize,
    offset: usize,
    height: usize,
    width: usize,
    message: Option<String>,
    listed: Vec<String>,
    out: Vec<String>,
}

#[derive(Deserialize)]
struct Golden {
    rows: Vec<FindingRow>,
    matrices: Matrices,
    totals: Totals,
    cases: Vec<Case>,
}

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/findings.json")).unwrap();

    for case in &golden.cases {
        let (mode, rows) = match case.mode.as_str() {
            "source" => (FindingsMode::Source, golden.rows.clone()),
            "reviewer" => (
                FindingsMode::Reviewer,
                golden.rows.iter().take(2).cloned().collect(),
            ),
            _ => (FindingsMode::Category, Vec::new()),
        };
        let sort = case.sort.as_ref().map(|input| SortState {
            column: FINDING_COLUMNS
                .iter()
                .map(|col| col.id)
                .find(|id| *id == input.column)
                .unwrap_or("missing"),
            desc: input.desc,
        });
        let list = list_findings(&rows, sort);
        let message = case.message.clone().unwrap_or_default();
        let frame = ViewFrame {
            height: case.height,
            width: case.width,
            window_label: "7d",
            sort,
            message: &message,
        };
        let totals = FindingsTotals {
            total: golden.totals.total,
            cross_source: golden.totals.cross_source,
            matrix: if case.view == "single" {
                &golden.matrices.single
            } else {
                &golden.matrices.multi
            },
        };
        let cursor = ListCursor {
            selected: case.selected,
            offset: case.offset,
        };

        assert_eq!(
            list.iter().map(|row| row.key.clone()).collect::<Vec<_>>(),
            case.listed,
            "{} order",
            case.name
        );
        assert_eq!(
            render_findings(&totals, mode, &list, cursor, &frame),
            case.out,
            "{}",
            case.name
        );
    }
}
