//! The hooks view against what `src/perf-hooks.ts` drew for the same rows (`tests/golden/hooks.json`, recorded from the TypeScript).

use ob_history::hooks::MissingPre;
use ob_perf::{
    HOOK_COLUMNS, HookExtras, HookOffender, HookRow, ListCursor, ViewFrame, list_hooks,
    render_hooks,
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
    selected: usize,
    offset: usize,
    height: usize,
    width: usize,
    #[serde(rename = "windowLabel")]
    window_label: String,
    message: Option<String>,
    rows: Vec<HookRow>,
    offenders: Vec<HookOffender>,
    missing: Missing,
    out: Vec<String>,
}

#[derive(Deserialize)]
struct Missing {
    calls: usize,
    missing: usize,
}

#[derive(Deserialize)]
struct Sort {
    column: String,
    desc: bool,
}

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/hooks.json")).unwrap();

    for case in golden.cases {
        let sort = case.sort.as_ref().and_then(|sort| {
            HOOK_COLUMNS
                .iter()
                .find(|column| column.id == sort.column)
                .map(|column| SortState {
                    column: column.id,
                    desc: sort.desc,
                })
        });
        let message = case.message.unwrap_or_default();
        let frame = ViewFrame {
            height: case.height,
            width: case.width,
            window_label: &case.window_label,
            sort,
            message: &message,
        };
        let cursor = ListCursor {
            selected: case.selected,
            offset: case.offset,
        };
        let extras = HookExtras {
            offenders: &case.offenders,
            missing: MissingPre {
                calls: case.missing.calls,
                missing: case.missing.missing,
            },
        };

        assert_eq!(
            render_hooks(&extras, &list_hooks(&case.rows, sort), cursor, &frame),
            case.out,
            "{}",
            case.name
        );
    }
}
