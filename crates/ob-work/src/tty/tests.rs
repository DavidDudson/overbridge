//! Parity of the terminal helpers with the TypeScript ones: `tests/golden/tty/cases.json` was recorded from `decodeViewerInput` and `clipAnsi`.

use serde_json::Value;

use super::input::{Input, decode};
use super::style::clip_ansi;

fn cases() -> Value {
    serde_json::from_str(include_str!("../../tests/golden/tty/cases.json")).unwrap_or(Value::Null)
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn number(value: &Value, key: &str) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(i64::MIN)
}

/// An input as the recorder wrote it.
pub(crate) fn input_of(value: &Value) -> Input {
    match text(value, "kind").as_str() {
        "key" => Input::Key(text(value, "key")),
        "wheel" => Input::Wheel(number(value, "lines")),
        "click" => Input::Click {
            col: number(value, "col"),
            row: number(value, "row"),
        },
        "drag" => Input::Drag {
            col: number(value, "col"),
            row: number(value, "row"),
        },
        _ => Input::Release {
            col: number(value, "col"),
            row: number(value, "row"),
        },
    }
}

fn each(name: &str) -> Vec<Value> {
    cases()
        .get(name)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

#[test]
fn decoding_matches_typescript() {
    let all = each("decode");

    assert_eq!(all.len(), 36);

    for case in all {
        let want: Vec<Input> = case
            .get("out")
            .and_then(Value::as_array)
            .map_or_default(|inputs| inputs.iter().map(input_of).collect());

        assert_eq!(decode(&text(&case, "in")), want, "{:?}", case.get("in"));
    }
}

#[test]
fn clipping_matches_typescript() {
    let all = each("clip");

    assert_eq!(all.len(), 18);

    for case in all {
        let width = usize::try_from(number(&case, "width")).unwrap_or(0);

        assert_eq!(
            clip_ansi(&text(&case, "in"), width),
            text(&case, "out"),
            "{:?}",
            case.get("in")
        );
    }
}
