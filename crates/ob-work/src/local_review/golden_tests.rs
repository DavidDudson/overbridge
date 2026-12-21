//! Replays `tests/golden/local-review.json`, recorded from the TypeScript pane, through the pure parts of the Rust one.

use std::collections::BTreeMap;

use ob_gui_diff::{Chunk, ChunkKind, ChunkNote, change_request, chunks_of};
use ob_proto::gui::{ReviewRow, Risk};
use pretty_assertions::assert_eq;
use serde_json::Value;

use super::list::{self, ListView};
use super::step::{Act, Ctx, Frame, Head, Item, Ui, body_height, notes_in, screen, step};
use crate::tty::input::Input;

const GOLDEN: &str = include_str!("../../tests/golden/local-review.json");

fn golden() -> Value {
    serde_json::from_str(GOLDEN).unwrap_or(Value::Null)
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn number(value: &Value) -> u64 {
    value.as_u64().unwrap_or_default()
}

fn size(value: &Value) -> usize {
    usize::try_from(number(value)).unwrap_or_default()
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().map(text).collect()
}

fn chunk(value: &Value) -> Chunk {
    Chunk {
        repo: text(&value["repo"]),
        file: text(&value["file"]),
        kind: if value["kind"] == "hunk" {
            ChunkKind::Hunk
        } else {
            ChunkKind::File
        },
        header: text(&value["header"]),
        lines: strings(&value["lines"]),
        new_start: number(&value["newStart"]),
        new_end: number(&value["newEnd"]),
    }
}

fn item(value: &Value) -> Item {
    let found = chunk(value);

    if found.file.is_empty() && found.kind == ChunkKind::File && found.lines.is_empty() {
        Item::failed(&found.repo, &found.header)
    } else {
        Item::hunk(found)
    }
}

fn risk(value: &Value) -> Risk {
    Risk {
        repo: text(&value["repo"]),
        file: text(&value["file"]),
        lines: value["lines"]
            .as_array()
            .map(|pair| (number(&pair[0]), number(&pair[1]))),
        why: text(&value["why"]),
    }
}

fn row(value: &Value) -> ReviewRow {
    ReviewRow {
        ws: text(&value["ws"]),
        summary: text(&value["summary"]),
        since: text(&value["since"]),
        claims: strings(&value["claims"]),
        iceboxed: value["iceboxed"] == true,
        risks: value["risks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(risk)
            .collect(),
    }
}

fn input(value: &Value) -> Input {
    if value["kind"] == "wheel" {
        Input::Wheel(value["lines"].as_i64().unwrap_or_default())
    } else {
        Input::Key(text(&value["key"]))
    }
}

#[test]
fn list_frames_match_typescript() {
    let golden = golden();
    let cases = golden["list"].as_array().cloned().unwrap_or_default();

    assert_eq!(cases.len(), 5);

    for case in cases {
        let rows: Vec<ReviewRow> = case["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .map(row)
            .collect();
        let message = text(&case["message"]);
        let lines = list::render(
            &rows,
            &ListView {
                selected: size(&case["selected"]),
                offset: size(&case["offset"]),
                height: size(&case["height"]),
                width: size(&case["width"]),
                message: &message,
                now_ms: case["now"].as_i64().unwrap_or_default(),
            },
        );

        assert_eq!(lines, strings(&case["lines"]), "{}", text(&case["name"]));
    }
}

#[test]
fn review_traces_match_typescript() {
    let golden = golden();
    let cases = golden["review"].as_array().cloned().unwrap_or_default();

    assert_eq!(cases.len(), 7);

    for case in cases {
        let name = text(&case["name"]);
        let items: Vec<Item> = case["chunks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(item)
            .collect();
        let risks: Vec<Risk> = case["risks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(risk)
            .collect();
        let head = Head {
            ws: &text(&case["head"]["ws"]),
            summary: &text(&case["head"]["summary"]),
        };
        let (rows, cols) = (size(&case["size"]["rows"]), size(&case["size"]["cols"]));
        let mut ui = Ui::new(BTreeMap::new());

        for (at, expected) in case["steps"].as_array().into_iter().flatten().enumerate() {
            let height = body_height(&ui, &items, &risks, &head, rows);
            let next = step(
                &ui,
                &input(&expected["input"]),
                &Ctx {
                    items: &items,
                    risks: &risks,
                    height,
                },
            );
            let label = format!("{name} step {at}");

            ui = next.ui;

            let act = match next.act {
                Act::None => "none",
                Act::Approve => "approve",
                Act::Send => "send",
                Act::Back => "back",
                Act::Reload => "reload",
            };
            let notes: Vec<(usize, String)> = notes_in(&ui, &items)
                .iter()
                .filter_map(|ask| {
                    items
                        .iter()
                        .position(|found| found.chunk == ask.chunk)
                        .map(|index| (index, ask.note.clone()))
                })
                .collect();
            let wanted: Vec<(usize, String)> = expected["notes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|pair| (size(&pair[0]), text(&pair[1])))
                .collect();

            assert_eq!(act, text(&expected["action"]), "{label} action");
            assert_eq!(
                next.notice.unwrap_or_default(),
                text(&expected["notice"]),
                "{label} notice"
            );
            assert_eq!(notes, wanted, "{label} notes");
            assert_eq!(
                (ui.at, ui.top),
                (size(&expected["at"]), size(&expected["top"])),
                "{label} place"
            );
            assert_eq!(
                screen(
                    &ui,
                    &items,
                    &risks,
                    &head,
                    &Frame {
                        size: (cols, rows),
                        notice: &text(&expected["notice"]),
                    }
                ),
                strings(&expected["lines"]),
                "{label} screen"
            );
        }
    }
}

#[test]
fn diffs_become_the_chunks_typescript_made() {
    let golden = golden();

    let cases = golden["diffs"].as_array().cloned().unwrap_or_default();

    assert_eq!(cases.len(), 3);

    for case in cases {
        let files = ob_diff::parse_diff(&text(&case["text"])).unwrap_or_default();
        let made = chunks_of("app", &files);
        let wanted: Vec<Chunk> = case["chunks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(chunk)
            .collect();

        assert_eq!(made, wanted, "{}", text(&case["name"]));
    }
}

#[test]
fn change_requests_match_typescript() {
    let golden = golden();

    let cases = golden["requests"].as_array().cloned().unwrap_or_default();

    assert_eq!(cases.len(), 3);

    for case in cases {
        let notes: Vec<ChunkNote> = case["notes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|ask| ChunkNote {
                chunk: chunk(&ask["chunk"]),
                note: text(&ask["note"]),
            })
            .collect();

        assert_eq!(
            change_request(&notes),
            text(&case["text"]),
            "{}",
            text(&case["name"])
        );
    }
}
