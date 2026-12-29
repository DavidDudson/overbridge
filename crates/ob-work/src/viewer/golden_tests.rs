//! The pure modules against golden output (\`tests/golden/viewer-core.json\`).

use ob_diff::{SideRow, SideText};
use pretty_assertions::assert_eq;
use serde_json::Value;

use super::rows::{inline_rows, pair_rows};
use super::term::{clip_ansi, fit, sgr_only, text_width};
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
