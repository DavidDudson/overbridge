//! Replays `proto/fixtures/turn/corpus.json`, recorded from the TypeScript code by `tools/turn-corpus.ts`: every case must
//! produce the same value.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::indexing_slicing,
    reason = "integration tests: a failed unwrap is the failure"
)]

use std::fs;
use std::path::Path;

use ob_turn::context::parse_context;
use ob_turn::diffcache::{focused_diff_args, key_of};
use ob_turn::ring::{
    EndExtra, RingTurn, Trees, TurnFile, end_turn, parse_ring, prompt_title, read_ring, ring_json,
    start_turn, turn_at,
};
use ob_turn::usage::{parse_usage, remember_context, take_transcript};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn corpus() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proto/fixtures/turn/corpus.json");

    serde_json::from_slice(&fs::read(path).expect("corpus file")).expect("corpus json")
}

fn section(c: &Value, name: &str) -> Vec<Value> {
    c[name]
        .as_array()
        .unwrap_or_else(|| panic!("section {name}"))
        .clone()
}

fn name_of(case: &Value) -> String {
    case["name"].as_str().unwrap_or("?").to_owned()
}

#[test]
fn usage_matches_typescript() {
    let c = corpus();
    let cases = section(&c, "usage");

    assert!(
        cases.len() > 60,
        "corpus holds the pinned and random usage cases"
    );

    for case in cases {
        let got = parse_usage(case["text"].as_str().unwrap()).map_or(Value::Null, |u| u.to_json());

        assert_eq!(got, case["out"], "usage: {}", name_of(&case));
    }
}

#[test]
fn context_matches_typescript() {
    let c = corpus();
    let usage = section(&c, "usage");

    for case in section(&c, "context") {
        let text = case.get("text").map_or_else(
            || {
                usage[case["ref"].as_u64().unwrap() as usize]["text"]
                    .as_str()
                    .unwrap()
            },
            |t| t.as_str().unwrap(),
        );
        let got = parse_context(text, case["prev"].as_f64(), case["home"].as_str())
            .map_or(Value::Null, |t| t.to_json());

        assert_eq!(got, case["out"], "context: {}", name_of(&case));
    }
}

#[test]
fn titles_match_typescript() {
    for case in section(&corpus(), "title") {
        let got = prompt_title(case["prompt"].as_str()).map_or(Value::Null, Value::from);

        assert_eq!(got, case["out"], "title of {}", case["prompt"]);
    }
}

#[test]
fn ring_files_match_typescript() {
    for (i, case) in section(&corpus(), "ringFiles").iter().enumerate() {
        let meta = tempfile::tempdir().unwrap();
        fs::create_dir_all(meta.path().join("turn")).unwrap();
        fs::write(
            meta.path().join("turn/w.ring.json"),
            case["text"].as_str().unwrap(),
        )
        .unwrap();

        assert_eq!(
            ring_json(&read_ring(meta.path(), "w")),
            case["out"],
            "ring file {i}"
        );
    }
}

fn trees(v: &Value) -> Trees {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(r, t)| (r.clone(), t.as_str().unwrap().to_owned()))
        .collect()
}

fn file_rows(v: &Value) -> Vec<TurnFile> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|f| TurnFile {
            repo: f["repo"].as_str().unwrap().to_owned(),
            path: f["path"].as_str().unwrap().to_owned(),
            added: f["added"].as_f64().unwrap(),
            deleted: f["deleted"].as_f64().unwrap(),
        })
        .collect()
}

#[test]
fn ring_operations_match_typescript() {
    for case in section(&corpus(), "ringOps") {
        let call = case["call"].as_array().unwrap();
        let ring = parse_ring(&call[1].to_string());
        let got = match call[0].as_str().unwrap() {
            "start" => ring_json(&start_turn(
                &ring,
                call[2].as_f64().unwrap(),
                trees(&call[3]),
                call[4].as_str().map(str::to_owned),
            )),
            "end" => {
                let extra = EndExtra {
                    ended_at: call[3]["endedAt"].as_f64(),
                    files: call[3].get("files").map(file_rows),
                };

                ring_json(&end_turn(&ring, &trees(&call[2]), &extra))
            }
            _ => turn_at(&ring, call[2].as_f64().unwrap()).map_or(Value::Null, RingTurn::to_json),
        };

        assert_eq!(got, case["out"], "ring op: {}", name_of(&case));
    }
}

#[test]
fn cache_keys_and_arguments_match_typescript() {
    for case in section(&corpus(), "cache") {
        let (base, target, ctx) = (
            case["base"].as_str().unwrap(),
            case["target"].as_str().unwrap(),
            u32::try_from(case["context"].as_u64().unwrap()).unwrap(),
        );

        assert_eq!(
            key_of(base, target, ctx),
            case["key"].as_str().unwrap(),
            "key of {base} {target} {ctx}"
        );
        assert_eq!(
            json!(focused_diff_args(ctx, base, Some(target))),
            case["args"],
            "args with target"
        );
        assert_eq!(
            json!(focused_diff_args(ctx, base, None)),
            case["argsNoTarget"],
            "args without target"
        );
    }
}

fn saved(meta: &Path) -> Value {
    let dir = meta.join("usage");

    let Some(entry) = fs::read_dir(&dir).ok().and_then(|mut d| d.next()) else {
        return Value::Null;
    };
    let entry = entry.unwrap();
    let mut doc: serde_json::Map<String, Value> =
        serde_json::from_slice(&fs::read(entry.path()).unwrap()).unwrap();
    doc.remove("path");
    let mut out = serde_json::Map::new();
    out.insert(
        "file".to_owned(),
        Value::from(entry.file_name().to_str().unwrap()),
    );
    out.extend(doc);

    Value::Object(out)
}

#[test]
fn transcript_offsets_match_typescript() {
    for case in section(&corpus(), "transcripts") {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let file = dir.path().join("t.jsonl");
        let name = file.to_str().unwrap();
        let mut got = Vec::new();

        fs::create_dir_all(&meta).unwrap();

        for op in case["ops"].as_array().unwrap() {
            match op["op"].as_str().unwrap() {
                "write" => {
                    let text = op["text"].as_str().map_or_else(
                        || {
                            format!("{}\n", op["line"].as_str().unwrap())
                                .repeat(op["times"].as_u64().unwrap() as usize)
                        },
                        str::to_owned,
                    );
                    fs::write(&file, text).unwrap();
                }
                "append" => {
                    use std::io::Write as _;
                    fs::OpenOptions::new()
                        .append(true)
                        .open(&file)
                        .unwrap()
                        .write_all(op["text"].as_str().unwrap().as_bytes())
                        .unwrap();
                }
                "remember" => {
                    remember_context(&meta, "my ws/1", name, op["end"].as_f64().unwrap()).unwrap();
                    got.push(json!({ "saved": saved(&meta) }));
                }
                _ => {
                    let taken = take_transcript(&meta, "my ws/1", name).unwrap();

                    got.push(json!({
                        "text": taken.as_ref().map(|t| &t.text),
                        "carry": taken.as_ref().and_then(|t| t.carry).map(|c| json!(c as i64)),
                        "saved": saved(&meta),
                    }));
                }
            }
        }

        assert_eq!(
            Value::Array(got),
            case["out"],
            "transcript: {}",
            name_of(&case)
        );
    }
}
