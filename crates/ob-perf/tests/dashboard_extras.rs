//! The dashboard's extra sections against what `src/perf-views.ts` drew (`tests/golden/dashboard-extras.json`).

use ob_perf::{
    CheckPressure, CommandRow, CycleRow, DashboardExtra, DenialRow, IdleWorkspace, PrRow,
    ReclaimRow, StageTally, Summary, dashboard_view,
};
use ob_table::SortState;
use pretty_assertions::assert_eq;
use serde::Deserialize;

const COLUMNS: [&str; 20] = [
    "cost",
    "pr",
    "first commit",
    "workspace",
    "ws",
    "runs",
    "stage",
    "in",
    "wall",
    "turns",
    "turn time",
    "tokens",
    "checks",
    "wait",
    "idle",
    "count",
    "name",
    "total",
    "merge",
    "asleep",
];

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Extra {
    prs: Vec<PrRow>,
    cycles: Vec<CycleRow>,
    pressure: Option<CheckPressure>,
    idle: Vec<IdleWorkspace>,
    idle_days: Option<f64>,
    stages: Vec<StageTally>,
    reclaims: Vec<ReclaimRow>,
    denials: Vec<DenialRow>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    summary: Summary,
    workspaces: usize,
    sorts: Vec<(String, String, bool)>,
    focus: Option<String>,
    extra: Extra,
    commands: Vec<CommandRow>,
    now: i64,
    lines: Vec<String>,
    tables: Vec<(String, usize)>,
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
    let golden: Golden =
        serde_json::from_str(include_str!("golden/dashboard-extras.json")).unwrap();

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
        let extra = &case.extra;
        let view = dashboard_view(
            &case.summary,
            case.workspaces,
            DashboardExtra {
                sorts: &sorts,
                focus: case.focus.as_deref(),
                prs: &extra.prs,
                cycles: &extra.cycles,
                pressure: extra.pressure.as_ref(),
                idle: &extra.idle,
                idle_days: extra.idle_days,
                stages: &extra.stages,
                reclaims: &extra.reclaims,
                denials: &extra.denials,
                commands: &case.commands,
                now: case.now,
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
    }
}
