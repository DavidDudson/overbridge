//! The sessions and repos views against what `src/perf-run.ts` drew (`tests/golden/sessions.json`).

use ob_perf::{
    ListCursor, REPO_COLUMNS, RepoSummary, ViewFrame, WORKSPACE_COLUMNS, WorkspaceSummary,
    render_repos, render_sessions,
};
use ob_table::SortState;
use pretty_assertions::assert_eq;
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    window: String,
    kind: String,
    selected: usize,
    offset: usize,
    width: usize,
    height: usize,
    message: String,
    sort: Option<(String, bool)>,
    list: serde_json::Value,
    out: Vec<String>,
}

#[derive(Deserialize)]
struct Golden {
    cases: Vec<Case>,
}

fn known(column: &str) -> &'static str {
    WORKSPACE_COLUMNS
        .iter()
        .map(|candidate| candidate.id)
        .chain(REPO_COLUMNS.iter().map(|candidate| candidate.id))
        .find(|id| *id == column)
        .unwrap_or("missing")
}

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/sessions.json")).unwrap();

    for case in &golden.cases {
        let frame = ViewFrame {
            height: case.height,
            width: case.width,
            window_label: &case.window,
            sort: case.sort.as_ref().map(|(column, desc)| SortState {
                column: known(column),
                desc: *desc,
            }),
            message: &case.message,
        };
        let cursor = ListCursor {
            selected: case.selected,
            offset: case.offset,
        };
        let out = if case.kind == "repo" {
            let list: Vec<RepoSummary> = serde_json::from_value(case.list.clone()).unwrap();

            render_repos(&list, cursor, &frame)
        } else {
            let list: Vec<WorkspaceSummary> = serde_json::from_value(case.list.clone()).unwrap();

            render_sessions(&list, cursor, &frame)
        };

        assert_eq!(
            out, case.out,
            "{} sel {} off {} {}x{} {:?}",
            case.kind, case.selected, case.offset, case.width, case.height, case.sort
        );
    }
}
