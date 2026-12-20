//! The pure modules against what the TypeScript printed (\`tests/golden/viewer-core.json\`, recorded from the deleted TypeScript viewer).

use ob_diff::{FileStatus, SideRow, SideText};
use pretty_assertions::assert_eq;
use serde_json::Value;

use super::input::{Input, decode};
use super::rows::{inline_rows, pair_rows};
use super::select::{Cell, Selection, paint_selection, plain_cols, selected_cols, selected_text};
use super::step::{
    Action, Column, Context, Layout, ViewerFile, ViewerState, file_at, footer, jump, list_row,
    list_top_for, step, summary_lines, widths,
};
use super::term::{clip_ansi, fit, sgr_only, text_width};
use super::view::DiffView;
use super::words::{paint_segs, word_segments};

fn golden() -> Value {
    serde_json::from_str(include_str!("../../tests/golden/viewer-core.json")).expect("golden json")
}

fn text(value: &Value) -> &str {
    value.as_str().expect("string")
}

fn number(value: &Value) -> usize {
    usize::try_from(value.as_u64().expect("number")).expect("fits")
}

fn cases(name: &str) -> Vec<Value> {
    golden()[name].as_array().expect("cases").clone()
}

fn side(value: &Value, flag: &str) -> Option<SideText> {
    value.is_object().then(|| SideText {
        text: text(&value["text"]).to_owned(),
        changed: value[flag].as_bool().expect("flag"),
    })
}

fn side_rows(value: &Value) -> Vec<SideRow> {
    value
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            row.get("note").map_or_else(
                || SideRow::Pair {
                    left: side(&row["left"], "removed"),
                    right: side(&row["right"], "added"),
                },
                |note| SideRow::Note(text(note).to_owned()),
            )
        })
        .collect()
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("list")
        .iter()
        .map(|item| text(item).to_owned())
        .collect()
}

fn file(value: &Value) -> ViewerFile {
    ViewerFile {
        label: text(&value["label"]).to_owned(),
        status: match text(&value["status"]) {
            "added" => FileStatus::Added,
            "deleted" => FileStatus::Deleted,
            "renamed" => FileStatus::Renamed,
            _ => FileStatus::Modified,
        },
        added: number(&value["added"]),
        removed: number(&value["removed"]),
        noise: value.get("noise").map(|noise| text(noise).to_owned()),
    }
}

fn view(value: &Value) -> DiffView {
    DiffView::parse(&value.to_string())
}

fn state(value: &Value) -> ViewerState {
    ViewerState {
        sel: number(&value["sel"]),
        top: number(&value["top"]),
        list_top: number(&value["listTop"]),
        summary: value["summary"].as_bool().expect("summary"),
    }
}

fn input(value: &Value) -> Input {
    let at = || (number(&value["col"]), number(&value["row"]));

    match text(&value["kind"]) {
        "key" => Input::Key(text(&value["key"]).to_owned()),
        "wheel" => Input::Wheel(value["lines"].as_i64().expect("lines")),
        "click" => Input::Click {
            col: at().0,
            row: at().1,
        },
        "drag" => Input::Drag {
            col: at().0,
            row: at().1,
        },
        _ => Input::Release {
            col: at().0,
            row: at().1,
        },
    }
}

fn selection(value: &Value) -> Selection {
    let cell = |at: &Value| Cell {
        col: number(&at["col"]),
        row: number(&at["row"]),
    };

    Selection {
        from: cell(&value["from"]),
        to: cell(&value["to"]),
    }
}

fn clock(_at: i64) -> String {
    "HH:MM".to_owned()
}

#[test]
fn colour_text_and_widths_match() {
    for case in cases("sgrOnly") {
        assert_eq!(sgr_only(text(&case["in"])), text(&case["out"]), "{case}");
    }

    for case in cases("clipAnsi") {
        assert_eq!(
            clip_ansi(text(&case["in"]), number(&case["width"])),
            text(&case["out"]),
            "{case}"
        );
    }
}

#[test]
fn fitting_and_widths_match() {
    for case in cases("fit") {
        assert_eq!(
            fit(text(&case["in"]), number(&case["width"])),
            text(&case["out"]),
            "{case}"
        );
    }

    for case in cases("textWidth") {
        assert_eq!(
            text_width(text(&case["in"])),
            number(&case["out"]),
            "{case}"
        );
    }

    for case in cases("widths") {
        let layout = if text(&case["layout"]) == "inline" {
            Layout::Inline
        } else {
            Layout::Split
        };
        let got = widths(number(&case["cols"]), layout);

        assert_eq!(
            (got.list, got.right),
            (number(&case["out"]["list"]), number(&case["out"]["right"])),
            "{case}"
        );
    }
}

#[test]
fn word_marks_match() {
    for case in cases("wordSegments") {
        let got = word_segments(text(&case["before"]), text(&case["after"]));
        let segs = |side: &[super::words::Seg]| -> Value {
            side.iter()
                .map(|seg| serde_json::json!({"text": seg.text, "changed": seg.changed}))
                .collect()
        };
        let (old, new, painted) =
            got.as_ref()
                .map_or((Value::Null, Value::Null, Value::Null), |pair| {
                    (
                        segs(&pair.old),
                        segs(&pair.new),
                        serde_json::json!([
                            paint_segs(&pair.old, "\u{1b}[31m"),
                            paint_segs(&pair.new, "\u{1b}[32m")
                        ]),
                    )
                });

        assert_eq!(
            (old, new, painted),
            (
                case["out"]["old"].clone(),
                case["out"]["new"].clone(),
                case["painted"].clone()
            ),
            "{case}"
        );
    }
}

#[test]
fn rows_match() {
    for case in cases("pairRows") {
        assert_eq!(
            pair_rows(&side_rows(&case["rows"]), number(&case["width"])),
            strings(&case["out"]),
            "{case}"
        );
    }

    for case in cases("inlineRows") {
        assert_eq!(
            inline_rows(&side_rows(&case["rows"]), number(&case["width"])),
            strings(&case["out"]),
            "{case}"
        );
    }
}

#[test]
fn list_and_summary_match() {
    for case in cases("listRow") {
        let got = list_row(
            &file(&case["file"]),
            case["selected"].as_bool().expect("selected"),
            number(&case["width"]),
        );

        assert_eq!(got, text(&case["out"]), "{case}");
    }

    for case in cases("listTopFor") {
        let args: Vec<usize> = case["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(number)
            .collect();

        assert_eq!(
            list_top_for(args[0], args[1], args[2], args[3]),
            number(&case["out"]),
            "{case}"
        );
    }

    for case in cases("fileAt") {
        let starts: Vec<usize> = case["starts"]
            .as_array()
            .expect("starts")
            .iter()
            .map(number)
            .collect();

        assert_eq!(
            file_at(&starts, number(&case["line"])),
            number(&case["out"]),
            "{case}"
        );
    }

    for case in cases("summary") {
        let files: Vec<ViewerFile> = case["files"]
            .as_array()
            .expect("files")
            .iter()
            .map(file)
            .collect();

        assert_eq!(
            summary_lines(
                &files,
                &view(&case["view"]),
                &strings(&case["stats"]),
                &clock
            ),
            strings(&case["out"]),
            "{case}"
        );
    }
    let empty = golden()["summaryEmpty"]["out"].clone();

    assert_eq!(
        summary_lines(&[], &DiffView::default(), &[], &clock),
        strings(&empty)
    );
}

#[test]
fn footers_match() {
    for case in cases("footer") {
        let column = if case["pane"].as_bool().expect("pane") {
            Column::Tab
        } else {
            Column::Overlay
        };
        let got = footer(
            &view(&case["view"]),
            case["summary"].as_bool().expect("summary"),
            column,
        );

        assert_eq!(got, text(&case["out"]), "{case}");
    }
}

#[test]
fn input_decodes() {
    for case in cases("decode") {
        let want: Vec<Input> = case["out"]
            .as_array()
            .expect("inputs")
            .iter()
            .map(input)
            .collect();

        assert_eq!(decode(text(&case["in"])), want, "{case}");
    }
}

fn action_named(name: &Value) -> Action {
    match text(name) {
        "quit" => Action::Quit,
        "mode" => Action::Mode,
        "scope" => Action::Scope,
        "context" => Action::Context,
        "refresh" => Action::Refresh,
        "older" => Action::Older,
        _ => Action::Newer,
    }
}

#[test]
fn steps_match() {
    let gold = golden();
    let starts: Vec<usize> = gold["stepCtx"]["starts"]
        .as_array()
        .expect("starts")
        .iter()
        .map(number)
        .collect();
    let ctx = Context {
        starts: &starts,
        doc_lines: number(&gold["stepCtx"]["docLines"]),
        summary_lines: number(&gold["stepCtx"]["summaryLines"]),
        height: number(&gold["stepCtx"]["height"]),
        list_width: number(&gold["stepCtx"]["listWidth"]),
    };

    for case in cases("step") {
        let got = step(&state(&case["state"]), &input(&case["input"]), &ctx);
        let action = case["out"].get("action").map(action_named);

        assert_eq!(
            (got.state, got.action),
            (state(&case["out"]["state"]), action),
            "{case}"
        );
    }

    for case in cases("jump") {
        let first = ViewerState {
            sel: 0,
            top: 0,
            list_top: 0,
            summary: false,
        };

        let sel = usize::try_from(case["sel"].as_i64().expect("sel").max(0)).expect("fits");

        assert_eq!(jump(&first, &ctx, sel), state(&case["out"]), "{case}");
    }
}

#[test]
fn selection_matches() {
    for case in cases("selectedCols") {
        let got = selected_cols(Some(&selection(&case["sel"])), number(&case["row"]));
        let want = case["out"].as_array().map(|pair| {
            (
                number(&pair[0]),
                pair[1]
                    .as_u64()
                    .map(|end| usize::try_from(end).expect("fits")),
            )
        });

        assert_eq!(got, want, "{case}");
    }

    for case in cases("paintSelection") {
        assert_eq!(
            paint_selection(text(&case["in"]), 2, Some(6)),
            text(&case["out"]),
            "{case}"
        );
    }

    for case in cases("plainCols") {
        assert_eq!(
            plain_cols(text(&case["in"]), 1, Some(7)),
            text(&case["out"]),
            "{case}"
        );
    }

    for case in cases("selectedText") {
        let rows = strings(&case["rows"]);

        assert_eq!(
            selected_text(&rows, &selection(&case["sel"]), number(&case["offset"])),
            text(&case["out"]),
            "{case}"
        );
    }
}
