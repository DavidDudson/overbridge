//! The screens, keys, word marks and input decoding equal the goldens (`tests/golden/ui.json`).

use ob_propose::{Batch, read_batch};
use serde_json::{Value, json};

use crate::input::{Input, decode};
use crate::text::clip_ansi;
use crate::ui::{Action, Mode, Room, UiState, color_diff_lines, screen, step};
use crate::word::{Seg, word_segments};

const GOLDEN: &str = include_str!("../tests/golden/ui.json");

fn golden() -> Value {
    serde_json::from_str(GOLDEN).expect("the golden file is JSON")
}

fn texts(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("an array")
        .iter()
        .map(|item| item.as_str().expect("a string").to_owned())
        .collect()
}

/// A batch the way the pane reads it: written to a scratch meta folder and read back.
fn batch_of(value: &Value) -> Batch {
    let meta = tempfile::tempdir().expect("scratch");

    std::fs::create_dir_all(meta.path().join("propose")).expect("folder");
    std::fs::write(meta.path().join("propose/work.json"), value.to_string()).expect("write");

    read_batch(meta.path(), "work")
}

fn state_of(value: &Value) -> UiState {
    UiState {
        notice: None,
        current: value.get("cur").and_then(Value::as_u64),
        top: usize::try_from(value["top"].as_u64().expect("top")).expect("small"),
        mode: if value["mode"] == "note" {
            Mode::Note
        } else {
            Mode::Review
        },
        input: value["input"].as_str().expect("input").to_owned(),
    }
}

fn segs(value: &Value) -> Vec<Seg> {
    value
        .as_array()
        .expect("segments")
        .iter()
        .map(|seg| Seg {
            text: seg["text"].as_str().expect("text").to_owned(),
            changed: seg["changed"] == true,
        })
        .collect()
}

#[test]
fn coloured_diffs_equal_typescript() {
    for case in golden()["colored"].as_array().expect("cases") {
        assert_eq!(
            color_diff_lines(&texts(&case["lines"])),
            texts(&case["out"]),
            "{}",
            case["lines"]
        );
    }
}

#[test]
fn word_marks_equal_typescript() {
    for case in golden()["pairs"].as_array().expect("cases") {
        let want = case["out"]
            .as_object()
            .map(|pair| (segs(&pair["old"]), segs(&pair["new"])));
        let got = word_segments(
            case["a"].as_str().expect("a"),
            case["b"].as_str().expect("b"),
        )
        .map(|pair| (pair.old, pair.new));

        assert_eq!(got, want, "{} / {}", case["a"], case["b"]);
    }
}

#[test]
fn decoded_input_equals_typescript() {
    for case in golden()["decode"].as_array().expect("cases") {
        let got: Vec<Value> = decode(case["data"].as_str().expect("data"))
            .into_iter()
            .map(|input| match input {
                Input::Key(key) => json!({"kind": "key", "key": key}),
                Input::Wheel(lines) => json!({"kind": "wheel", "lines": lines}),
                Input::Paste(_) | Input::Other => Value::Null,
            })
            .collect();
        let want: Vec<Value> = case["out"]
            .as_array()
            .expect("inputs")
            .iter()
            .map(|input| {
                if input["kind"] == "key" || input["kind"] == "wheel" {
                    input.clone()
                } else {
                    Value::Null
                }
            })
            .collect();

        assert_eq!(got, want, "{}", case["data"]);
    }
}

#[test]
fn clipping_equals_typescript() {
    for case in golden()["clip"].as_array().expect("cases") {
        let width = usize::try_from(case["w"].as_u64().expect("w")).expect("small");

        assert_eq!(
            clip_ansi(case["s"].as_str().expect("s"), width),
            case["out"].as_str().expect("out"),
            "{}",
            case["s"]
        );
    }
}

#[test]
fn screens_equal_typescript() {
    for case in golden()["screens"].as_array().expect("cases") {
        let rows = usize::try_from(case["size"]["rows"].as_u64().expect("rows")).expect("small");
        let cols = usize::try_from(case["size"]["cols"].as_u64().expect("cols")).expect("small");
        let got = screen(
            &state_of(&case["state"]),
            &batch_of(&case["batch"]),
            rows,
            cols,
        );

        assert_eq!(got, texts(&case["lines"]), "{} {rows}x{cols}", case["name"]);
    }
}

#[test]
fn key_steps_equal_typescript() {
    let room = Room {
        body: 20,
        height: 5,
    };

    for case in golden()["steps"].as_array().expect("cases") {
        let Some(before) = case.get("before") else {
            continue;
        };
        let key = case["key"].as_str().expect("key");
        let got = step(&state_of(before), &Input::Key(key.to_owned()), room);
        let kind = match &got.action {
            Action::None => "none",
            Action::Approve => "approve",
            Action::Deny => "deny",
            Action::Edit => "edit",
            Action::Change(_) => "change",
            Action::Rewrite(_) => "rewrite",
            Action::Quit => "quit",
        };

        assert_eq!(
            kind,
            case["action"]["kind"].as_str().expect("kind"),
            "{key}"
        );

        if let Action::Change(note) = &got.action {
            assert_eq!(Some(note.as_str()), case["action"]["note"].as_str());
        }

        assert_eq!(got.state, state_of(&case["after"]), "{key}");
    }
}

#[test]
fn a_long_reply_is_wrapped_so_nothing_to_be_posted_is_hidden() {
    let batch = batch_of(&json!({"v": 1, "nextId": 2, "proposals": [{
        "id": 1, "dir": "app", "file": "PRRT_1", "kind": "reply", "why": "w",
        "diff": "+abcdefghij", "status": "pending", "rev": 0,
        "reply": {"thread": "PRRT_1", "body": "abcdefghij", "seen": []},
    }]}));
    let state = UiState {
        current: Some(1),
        ..UiState::initial()
    };
    let shown: Vec<String> = screen(&state, &batch, 8, 5)
        .iter()
        .map(|line| strip(line))
        .filter(|line| line.starts_with('+'))
        .collect();

    assert_eq!(shown, ["+abcd", "+efgh", "+ij"]);
}

fn strip(line: &str) -> String {
    line.split('\u{1b}')
        .enumerate()
        .map(|(at, part)| {
            if at == 0 {
                part
            } else {
                part.split_once('m').map_or("", |(_, rest)| rest)
            }
        })
        .collect()
}
