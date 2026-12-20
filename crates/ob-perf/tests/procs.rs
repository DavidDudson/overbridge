//! The process view against what `src/perf-procs.ts` drew for the same samples (`tests/golden/procs.json`, recorded from the TypeScript).

use ob_perf::{
    GroupKind, ListCursor, PROC_COLUMNS, ProcsState, UsageSnapshot, ViewFrame, proc_rows,
    render_procs,
};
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
    tree: bool,
    expanded: Vec<String>,
    selected: usize,
    offset: usize,
    height: usize,
    width: usize,
    message: Option<String>,
    snapshot: Option<UsageSnapshot>,
    rows: Vec<WantedRow>,
    out: Vec<String>,
}

#[derive(Deserialize)]
struct WantedRow {
    key: String,
    group: String,
    depth: usize,
    text: String,
    kind: GroupKind,
    #[serde(rename = "isGroup")]
    is_group: bool,
}

#[derive(Deserialize)]
struct Sort {
    column: String,
    desc: bool,
}

const NOW: i64 = 1_700_000_000_000;

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/procs.json")).unwrap();

    for case in golden.cases {
        let sort = case.sort.as_ref().and_then(|sort| {
            PROC_COLUMNS
                .iter()
                .find(|column| column.id == sort.column)
                .map(|column| SortState {
                    column: column.id,
                    desc: sort.desc,
                })
        });
        let rows = proc_rows(case.snapshot.as_ref(), case.tree, &case.expanded, sort);
        let got: Vec<(String, String, usize, String, GroupKind, bool)> = rows
            .iter()
            .map(|row| {
                (
                    row.key.clone(),
                    row.group.clone(),
                    row.depth,
                    row.text.clone(),
                    row.kind,
                    row.is_group,
                )
            })
            .collect();
        let want: Vec<(String, String, usize, String, GroupKind, bool)> = case
            .rows
            .into_iter()
            .map(|row| {
                (
                    row.key,
                    row.group,
                    row.depth,
                    row.text,
                    row.kind,
                    row.is_group,
                )
            })
            .collect();

        assert_eq!(got, want, "{} rows", case.name);

        let message = case.message.unwrap_or_default();
        let frame = ViewFrame {
            height: case.height,
            width: case.width,
            window_label: "",
            sort,
            message: &message,
        };
        let cursor = ListCursor {
            selected: case.selected,
            offset: case.offset,
        };
        let state = ProcsState {
            snapshot: case.snapshot.as_ref(),
            tree: case.tree,
            now: NOW,
        };

        assert_eq!(
            render_procs(&rows, cursor, &frame, &state),
            case.out,
            "{}",
            case.name
        );
    }
}
