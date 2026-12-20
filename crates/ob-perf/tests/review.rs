//! The Mob review view against what `src/perf-review.ts` drew for the same panels (`tests/golden/review.json`, recorded from the TypeScript).

use ob_perf::{
    ListCursor, REVIEWER_COLUMNS, RUN_COLUMNS, ReviewList, ReviewScope, ReviewerRow, RunRow,
    ViewFrame, list_reviewers, list_runs, render_review,
};
use ob_table::SortState;
use pretty_assertions::assert_eq;
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
    reviewers: Vec<ReviewerRow>,
    runs: Vec<RunRow>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct SortIn {
    column: String,
    desc: bool,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    kind: String,
    sort: Option<SortIn>,
    listed: Option<Vec<String>>,
    #[serde(rename = "listedAt")]
    listed_at: Option<Vec<i64>>,
    repo: Option<String>,
    ws: Option<String>,
    selected: usize,
    offset: usize,
    height: usize,
    width: usize,
    message: Option<String>,
    out: Vec<String>,
}

const NOW: i64 = 1_700_000_000_000;

fn sort_of(sort: &SortIn, ids: &[&'static str]) -> SortState {
    SortState {
        column: ids
            .iter()
            .copied()
            .find(|id| *id == sort.column)
            .unwrap_or("missing"),
        desc: sort.desc,
    }
}

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/review.json")).unwrap();
    let reviewer_ids: Vec<&'static str> = REVIEWER_COLUMNS.iter().map(|col| col.id).collect();
    let run_ids: Vec<&'static str> = RUN_COLUMNS.iter().map(|col| col.id).collect();

    for case in &golden.cases {
        let message = case.message.clone().unwrap_or_default();
        let cursor = ListCursor {
            selected: case.selected,
            offset: case.offset,
        };
        let scope = ReviewScope {
            repo: case.repo.as_deref(),
            ws: case.ws.as_deref(),
        };
        let reviewers = case.kind == "reviewers";
        let sort = case
            .sort
            .as_ref()
            .map(|input| sort_of(input, if reviewers { &reviewer_ids } else { &run_ids }));
        let frame = ViewFrame {
            height: case.height,
            width: case.width,
            window_label: if case.name.starts_with("empty") {
                "1h"
            } else {
                "7d"
            },
            sort,
            message: &message,
        };
        let out = if reviewers {
            let expected = case.listed.clone().unwrap_or_default();
            let input = if expected.is_empty() {
                Vec::new()
            } else {
                golden.reviewers.clone()
            };
            let list = list_reviewers(&input, sort);

            assert_eq!(
                list.iter().map(|row| row.name.clone()).collect::<Vec<_>>(),
                expected,
                "{} order",
                case.name
            );
            render_review(ReviewList::Reviewers(&list), cursor, &frame, scope, NOW)
        } else {
            let expected = case.listed_at.clone().unwrap_or_default();
            let input = if expected.is_empty() {
                Vec::new()
            } else {
                golden.runs.clone()
            };
            let list = list_runs(&input, sort);

            assert_eq!(
                list.iter().map(|row| row.at).collect::<Vec<_>>(),
                expected,
                "{} order",
                case.name
            );
            render_review(ReviewList::Runs(&list), cursor, &frame, scope, NOW)
        };

        assert_eq!(out, case.out, "{}", case.name);
    }
}
