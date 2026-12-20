//! The dashboard against what `src/perf-views.ts` drew for the same summaries (`tests/golden/dashboard.json`).

use ob_perf::{DashboardExtra, Summary, ViewFrame, dashboard_view, render_dashboard};
use ob_table::SortState;
use pretty_assertions::assert_eq;
use serde::Deserialize;

const COLUMNS: [&str; 16] = [
    "name", "calls", "time", "share", "mean", "runs", "failed", "queued", "turns", "tokens",
    "cost", "tools", "tool", "skills", "bash", "checks",
];

#[derive(Deserialize)]
struct Render {
    offset: usize,
    height: usize,
    width: usize,
    message: Option<String>,
    out: Vec<String>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    summary: Summary,
    workspaces: usize,
    sorts: Vec<(String, String, bool)>,
    focus: Option<String>,
    lines: Vec<String>,
    tables: Vec<(String, usize)>,
    renders: Vec<Render>,
}

#[derive(Deserialize)]
struct Golden {
    cases: Vec<Case>,
}

fn known(column: &str) -> &'static str {
    COLUMNS
        .iter()
        .find(|candidate| **candidate == column)
        .copied()
        .unwrap_or("missing")
}

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/dashboard.json")).unwrap();

    for case in &golden.cases {
        let sorts: Vec<(&str, SortState)> = case
            .sorts
            .iter()
            .map(|(id, column, desc)| {
                (
                    id.as_str(),
                    SortState {
                        column: known(column),
                        desc: *desc,
                    },
                )
            })
            .collect();
        let view = dashboard_view(
            &case.summary,
            case.workspaces,
            DashboardExtra {
                sorts: &sorts,
                focus: case.focus.as_deref(),
                ..DashboardExtra::default()
            },
        );

        assert_eq!(view.lines, case.lines, "{} lines", case.name);
        assert_eq!(
            view.tables
                .iter()
                .map(|table| (table.id.to_owned(), table.line))
                .collect::<Vec<_>>(),
            case.tables,
            "{} tables",
            case.name
        );

        for render in &case.renders {
            let message = render.message.clone().unwrap_or_default();
            let frame = ViewFrame {
                height: render.height,
                width: render.width,
                window_label: "7d",
                sort: None,
                message: &message,
            };

            assert_eq!(
                render_dashboard(&view.lines, render.offset, &frame),
                render.out,
                "{} at {}",
                case.name,
                render.offset
            );
        }
    }
}
