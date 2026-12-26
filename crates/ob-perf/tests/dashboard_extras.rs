use ob_perf::{
    CheckPressure, CommandRow, CycleRow, DashboardExtra, DenialRow, IdleWorkspace, PrRow,
    ReclaimRow, StageTally, Summary, TaskRow, dashboard_view,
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
                tasks: &[],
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

#[test]
fn tokens_rank_by_input_plus_output_and_an_unsplit_record_reads_unknown() {
    let summary: Summary = serde_json::from_value(serde_json::json!({
        "skillTokens": {
            "cached": { "turns": 1, "tokens": 900_100, "cacheTokens": 900_000 },
            "talkative": { "turns": 1, "tokens": 6000, "cacheTokens": 1000 },
            "old": { "turns": 1, "tokens": 800_000 },
        }
    }))
    .unwrap();
    let stages: Vec<StageTally> = serde_json::from_value(serde_json::json!([{
        "stage": "plan", "inputTokens": 50_300, "outputTokens": 200,
        "cacheReadTokens": 40_000, "cacheCreateTokens": 10_000,
        "subagentTokens": 70_000,
    }]))
    .unwrap();

    let view = dashboard_view(
        &summary,
        1,
        DashboardExtra {
            stages: &stages,
            ..DashboardExtra::default()
        },
    );
    let rows: Vec<String> = view
        .lines
        .iter()
        .filter(|line| {
            ["cached", "talkative", "old", "plan"]
                .iter()
                .any(|name| line.trim_start().starts_with(name))
        })
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();

    assert_eq!(
        rows,
        [
            "talkative 1 turns 5000 real 1000 cache n/a",
            "cached 1 turns 100 real 900.0k cache n/a",
            "old 1 turns unknown real unknown cache n/a",
            "plan 0× 0ms 0.0% 0 turns 0ms unknown real unknown cache wait 0ms",
        ]
    );
}

#[test]
fn the_tasks_section_lists_each_workspace_and_marks_removed_ones() {
    let tasks: Vec<TaskRow> = serde_json::from_str(
        r#"[{"ws":"live","left":2,"blocked":1,"acsMet":1,"acsSkipped":1,"acsOpen":3},
            {"ws":"gone","left":1,"removed":true}]"#,
    )
    .unwrap();

    let view = dashboard_view(
        &Summary::default(),
        0,
        DashboardExtra {
            sorts: &[],
            focus: None,
            prs: &[],
            cycles: &[],
            pressure: None,
            idle: &[],
            idle_days: None,
            stages: &[],
            tasks: &tasks,
            reclaims: &[],
            denials: &[],
            commands: &[],
            now: 0,
        },
    );

    let start = view
        .tables
        .iter()
        .find(|table| table.id == "tasks")
        .unwrap()
        .line;
    let text = view.lines[start..].join("\n");
    assert!(
        text.contains("live                          left   2  blocked   1  AC 1/4 · 1 skipped"),
        "{text}"
    );
    assert!(
        text.contains("gone                          left   1  blocked   0  AC 0/0  (removed)"),
        "{text}"
    );
    assert!(!text.contains("\u{1b}[2mlive"), "{text}");
    assert!(text.contains("\u{1b}[2mgone"), "{text}");
}

#[test]
fn the_tasks_section_keeps_every_workspace() {
    let tasks: Vec<TaskRow> = (0..13)
        .map(|at| serde_json::from_value(serde_json::json!({"ws": format!("ws-{at:02}")})).unwrap())
        .collect();

    let view = dashboard_view(
        &Summary::default(),
        0,
        DashboardExtra {
            sorts: &[],
            focus: None,
            prs: &[],
            cycles: &[],
            pressure: None,
            idle: &[],
            idle_days: None,
            stages: &[],
            tasks: &tasks,
            reclaims: &[],
            denials: &[],
            commands: &[],
            now: 0,
        },
    );

    let text = view.lines.join("\n");
    assert!(text.contains("ws-12"), "{text}");
}
