//! Replays `proto/fixtures/turn/corpus.json`, frozen from the TypeScript code and edited by hand since: every case must
//! produce the same value.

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

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

fn corpus() -> Fallible<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proto/fixtures/turn/corpus.json");

    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn section(ch: &Value, name: &str) -> Fallible<Vec<Value>> {
    Ok(ch
        .get(name)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("section {name}"))?
        .clone())
}

fn text_of<'a>(value: &'a Value, key: &str) -> Fallible<&'a str> {
    Ok(value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("string field {key}"))?)
}

fn number_of(value: &Value, key: &str) -> Fallible<f64> {
    Ok(value
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("number field {key}"))?)
}

fn write_text(op: &Value) -> Fallible<String> {
    if let Some(text) = op.get("text").and_then(Value::as_str) {
        return Ok(text.to_owned());
    }
    let line = text_of(op, "line")?;
    let times = op
        .get("times")
        .and_then(Value::as_u64)
        .ok_or("a write has no times")?;

    Ok(format!("{line}\n").repeat(usize::try_from(times)?))
}

fn name_of(case: &Value) -> String {
    case["name"].as_str().unwrap_or("?").to_owned()
}

#[test]
fn usage_matches_typescript() {
    let ch = corpus().unwrap();
    let cases = section(&ch, "usage").unwrap();

    assert!(
        cases.len() > 60,
        "corpus holds the pinned and random usage cases"
    );

    for case in cases {
        let got =
            parse_usage(case["text"].as_str().unwrap()).map_or(Value::Null, |url| url.to_json());

        assert_eq!(got, case["out"], "usage: {}", name_of(&case));
    }
}

#[test]
fn context_matches_typescript() {
    let ch = corpus().unwrap();
    let usage = section(&ch, "usage").unwrap();

    for case in section(&ch, "context").unwrap() {
        let text = case.get("text").map_or_else(
            || {
                usage[usize::try_from(case["ref"].as_u64().unwrap()).unwrap()]["text"]
                    .as_str()
                    .unwrap()
            },
            |tail| tail.as_str().unwrap(),
        );
        let got = parse_context(text, case["prev"].as_f64(), case["home"].as_str())
            .map_or(Value::Null, |tail| tail.to_json());

        assert_eq!(got, case["out"], "context: {}", name_of(&case));
    }
}

#[test]
fn titles_match_typescript() {
    for case in section(&corpus().unwrap(), "title").unwrap() {
        let got = prompt_title(case["prompt"].as_str()).map_or(Value::Null, Value::from);

        assert_eq!(got, case["out"], "title of {}", case["prompt"]);
    }
}

#[test]
fn ring_files_match_typescript() {
    for (idx, case) in section(&corpus().unwrap(), "ringFiles")
        .unwrap()
        .iter()
        .enumerate()
    {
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
            "ring file {idx}"
        );
    }
}

fn trees(value: &Value) -> Fallible<Trees> {
    value
        .as_object()
        .ok_or("trees object")?
        .iter()
        .map(|(rule, text)| Ok((rule.clone(), text.as_str().ok_or("tree id")?.to_owned())))
        .collect()
}

fn file_rows(value: &Value) -> Fallible<Vec<TurnFile>> {
    value
        .as_array()
        .ok_or("files array")?
        .iter()
        .map(|file| {
            Ok(TurnFile {
                repo: text_of(file, "repo")?.to_owned(),
                path: text_of(file, "path")?.to_owned(),
                added: number_of(file, "added")?,
                deleted: number_of(file, "deleted")?,
            })
        })
        .collect()
}

#[test]
fn ring_operations_match_typescript() {
    for case in section(&corpus().unwrap(), "ringOps").unwrap() {
        let call = case["call"].as_array().unwrap();
        let ring = parse_ring(&call[1].to_string());
        let got = match call[0].as_str().unwrap() {
            "start" => ring_json(&start_turn(
                &ring,
                call[2].as_f64().unwrap(),
                trees(&call[3]).unwrap(),
                call[4].as_str().map(str::to_owned),
            )),
            "end" => {
                let extra = EndExtra {
                    ended_at: call[3]["endedAt"].as_f64(),
                    files: call[3].get("files").map(file_rows).transpose().unwrap(),
                };

                ring_json(&end_turn(&ring, &trees(&call[2]).unwrap(), &extra))
            }
            _ => turn_at(&ring, call[2].as_f64().unwrap()).map_or(Value::Null, RingTurn::to_json),
        };

        assert_eq!(got, case["out"], "ring op: {}", name_of(&case));
    }
}

#[test]
fn cache_keys_and_arguments_match_typescript() {
    for case in section(&corpus().unwrap(), "cache").unwrap() {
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

fn saved(meta: &Path) -> Fallible<Value> {
    let dir = meta.join("usage");

    let Some(entry) = fs::read_dir(&dir).ok().and_then(|mut dep| dep.next()) else {
        return Ok(Value::Null);
    };
    let entry = entry?;
    let mut doc: serde_json::Map<String, Value> = serde_json::from_slice(&fs::read(entry.path())?)?;
    doc.remove("path");
    let mut out = serde_json::Map::new();
    out.insert(
        "file".to_owned(),
        Value::from(entry.file_name().to_str().ok_or("utf-8 file name")?),
    );
    out.extend(doc);

    Ok(Value::Object(out))
}

#[test]
fn transcript_offsets_match_typescript() {
    for case in section(&corpus().unwrap(), "transcripts").unwrap() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let file = dir.path().join("t.jsonl");
        let name = file.to_str().unwrap();
        let mut got = Vec::new();

        fs::create_dir_all(&meta).unwrap();

        for op in case["ops"].as_array().unwrap() {
            match op["op"].as_str().unwrap() {
                "write" => {
                    fs::write(&file, write_text(op).unwrap()).unwrap();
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
                    got.push(json!({ "saved": saved(&meta).unwrap() }));
                }
                _ => {
                    let taken = take_transcript(&meta, "my ws/1", name).unwrap();

                    got.push(json!({
                        "text": taken.as_ref().map(|tail| &tail.text),
                        "carry": taken.as_ref().and_then(|tail| tail.carry).map(|ch| json!(ch.to_string().parse::<i64>().unwrap())),
                        "saved": saved(&meta).unwrap(),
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
