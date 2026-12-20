//! The commands view against what `src/perf-views.ts` drew for the same rows (`tests/golden/commands.json`, recorded from the TypeScript).

use ob_perf::{
    COMMAND_COLUMNS, CommandRow, CommandSource, FilterNote, ListCursor, ViewFrame, list_commands,
    render_commands,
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
    source: String,
    sort: Option<Sort>,
    selected: usize,
    offset: usize,
    height: usize,
    width: usize,
    #[serde(rename = "windowLabel")]
    window_label: String,
    message: Option<String>,
    filter: Option<Filter>,
    rows: Vec<CommandRow>,
    out: Vec<String>,
}

#[derive(Deserialize)]
struct Sort {
    column: String,
    desc: bool,
}

#[derive(Deserialize)]
struct Filter {
    note: String,
    total: usize,
}

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/commands.json")).unwrap();

    for case in golden.cases {
        let sort = case.sort.as_ref().and_then(|sort| {
            COMMAND_COLUMNS
                .iter()
                .find(|column| column.id == sort.column)
                .map(|column| SortState {
                    column: column.id,
                    desc: sort.desc,
                })
        });
        let source = match case.source.as_str() {
            "bash" => CommandSource::Bash,
            "check" => CommandSource::Check,
            _ => CommandSource::All,
        };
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
        let rows = list_commands(&case.rows, source, sort);
        let filter = case.filter.as_ref().map_or_else(
            || FilterNote {
                note: "",
                total: rows.len(),
            },
            |filter| FilterNote {
                note: &filter.note,
                total: filter.total,
            },
        );

        assert_eq!(
            render_commands(&rows, cursor, &frame, source, &filter),
            case.out,
            "{}",
            case.name
        );
    }
}
