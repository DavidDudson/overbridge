//! Replays `proto/fixtures/nudge/corpus.json` (frozen, edited by hand): every case must give the
//! same value, advice text included. A rule change edits the case in the same commit as the Rust.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_shellview::shell_view;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use crate::approvals::approvals_advice;
use crate::missing_path::{PathFs, PathScope, missing_path, nearest};
use crate::read_nudge::{
    ReadDeps, ReadState, cd_advice, paths_in_output, read_advice_for, scan, segments,
};
use crate::repl_chain::chain_advice_for;
use ob_comments::added_comments;

const CORPUS: &str = include_str!("../../../proto/fixtures/nudge/corpus.json");

fn cases(section: &str) -> Vec<Value> {
    let corpus: Value = serde_json::from_str(CORPUS).unwrap();

    corpus[section].as_array().unwrap().clone()
}

fn text_of(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|value| text_of(value).to_owned())
        .collect()
}

fn opt(text: Option<String>) -> Value {
    text.map_or(Value::Null, Value::from)
}

#[test]
fn read_scans_match() {
    let all = cases("read");

    assert!(all.len() > 500);

    for case in &all {
        let got = scan(
            &shell_view(text_of(&case["cmd"])),
            &strings(&case["prior"]),
            &strings(&case["output"]),
            crate::providers::PROVIDERS.vocabulary(),
        );

        assert_eq!(
            json!({"advice": opt(got.advice), "searched": got.searched, "ran": got.ran}),
            case["out"],
            "{} after {} printing {}",
            case["cmd"],
            case["prior"],
            case["output"]
        );
    }
}

#[test]
fn output_paths_match() {
    for case in cases("read") {
        let stdout = case["output"]
            .as_array()
            .unwrap()
            .iter()
            .map(|path| format!("{}:1:x", text_of(path)))
            .collect::<Vec<_>>()
            .join("\n");

        assert_eq!(
            paths_in_output(&stdout),
            strings(&case["output"]),
            "{stdout}"
        );
    }
}

#[test]
fn cd_advice_matches() {
    for case in cases("cd") {
        assert_eq!(
            opt(cd_advice(
                &shell_view(text_of(&case["cmd"])),
                text_of(&case["cwd"])
            )),
            case["out"],
            "{}",
            case["cmd"]
        );
    }
}

#[test]
fn segments_match() {
    for case in cases("segments") {
        assert_eq!(
            json!(segments(text_of(&case["cmd"]))),
            case["out"],
            "{}",
            case["cmd"]
        );
    }
}

struct Mem {
    state: RefCell<Option<ReadState>>,
    now: Cell<u64>,
}

impl ReadDeps for Mem {
    fn load(&self) -> Option<ReadState> {
        self.state.borrow().clone()
    }

    fn save(&self, state: &ReadState) {
        *self.state.borrow_mut() = Some(state.clone());
    }

    fn now(&self) -> u64 {
        self.now.get()
    }

    fn window_ms(&self) -> u64 {
        300_000
    }
}

#[test]
fn the_read_store_matches() {
    for case in cases("store") {
        let mem = Mem {
            state: RefCell::new(None),
            now: Cell::new(0),
        };
        let out: Vec<Value> = case["run"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| {
                mem.now.set(step["at"].as_u64().unwrap());

                opt(read_advice_for(
                    &shell_view(text_of(&step["cmd"])),
                    text_of(&step["stdout"]),
                    &mem,
                    crate::providers::PROVIDERS.vocabulary(),
                ))
            })
            .collect();
        let state = mem
            .state
            .borrow()
            .as_ref()
            .map_or(Value::Null, ReadState::to_json);

        assert_eq!(Value::from(out), case["out"], "{}", case["run"]);
        assert_eq!(state, case["state"], "{}", case["run"]);
    }
}

fn now_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

#[test]
fn repl_chains_match() {
    let tmp = tempfile::tempdir().unwrap();

    for (number, case) in cases("chain").iter().enumerate() {
        let dir = tmp.path().join(format!("chain{number}"));
        let out: Vec<Value> = case["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| {
                let ahead = op["ahead"].as_u64().unwrap_or(0);

                opt(chain_advice_for(
                    text_of(&op["event"]),
                    op["tool"].as_str(),
                    &dir,
                    "w",
                    now_ms() + ahead,
                ))
            })
            .collect();
        let size = fs::metadata(dir.join("w.chain")).map_or(Value::Null, |item| json!(item.len()));

        assert_eq!(Value::from(out), case["out"], "{}", case["ops"]);
        assert_eq!(size, case["size"], "{}", case["ops"]);
    }
}

#[test]
fn comments_match() {
    for case in cases("comments") {
        let got = added_comments(text_of(&case["path"]), text_of(&case["patch"]));
        let comments: Vec<Value> = got
            .comments
            .iter()
            .map(|comment| json!({"line": comment.line, "text": comment.text}))
            .collect();

        assert_eq!(
            json!({"comments": comments, "docs": got.docs}),
            case["out"],
            "{} {}",
            case["path"],
            case["patch"]
        );
    }
}

#[test]
fn approval_nudges_match() {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let text = root.display().to_string();

    for (number, case) in cases("approvals").iter().enumerate() {
        let meta = root.join(format!("approvals{number}"));

        fs::create_dir_all(meta.join("agent")).unwrap();

        let out: Vec<Value> = case["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| {
                if let Some(kinds) = op["marker"].as_array() {
                    let text: String = kinds.iter().flat_map(|kind| [text_of(kind), "\n"]).collect();

                    fs::write(meta.join("agent/w.approvals"), text).unwrap();
                }

                if op["clear"] == true {
                    drop(fs::remove_file(meta.join("agent/w.approvals.seen.json")));
                }

                let path = format!("{text}/w/{}", text_of(&op["rel"]));
                let added = op["added"].as_array().unwrap();
                let mut lines = vec![json!(" keep")];

                lines.extend(added.iter().map(|added| json!(format!("+{}", text_of(added)))));

                let mut input = json!({
                    "tool_name": op["tool"].as_str().unwrap_or("Edit"),
                    "tool_use_id": op["id"].as_str().unwrap_or(""),
                    "tool_input": {"file_path": path},
                });

                if op["noResponse"] != true {
                    input["tool_response"] = json!({"filePath": path, "structuredPatch": [{"oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 1 + added.len(), "lines": lines}]});
                }

                opt(approvals_advice(&root, &meta, "w", &input).map(|advice| advice.replace(&text, "<root>")))
            })
            .collect();

        assert_eq!(Value::from(out), case["out"], "{}", case["ops"]);
    }
}

#[test]
fn nearest_names_match() {
    for case in cases("nearest") {
        let entries = strings(&case["entries"]);

        assert_eq!(
            opt(nearest(text_of(&case["name"]), &entries).map(str::to_owned)),
            case["out"],
            "{}",
            case["name"]
        );
    }
}

struct Model {
    files: Vec<&'static str>,
    dirs: Vec<&'static str>,
    big: usize,
}

impl Model {
    fn all(&self) -> Vec<String> {
        self.files
            .iter()
            .chain(&self.dirs)
            .map(|path| (*path).to_owned())
            .chain((0..self.big).map(|index| format!("/w/ws/repo/big/f{index}.txt")))
            .collect()
    }
}

impl PathFs for Model {
    fn exists(&self, path: &str) -> bool {
        self.all().iter().any(|known| known == path) || (self.big > 0 && path == "/w/ws/repo/big")
    }

    fn list(&self, path: &str) -> Vec<String> {
        let prefix = format!("{path}/");

        self.all()
            .iter()
            .filter_map(|fmt| {
                fmt.strip_prefix(&prefix)
                    .filter(|rest| !rest.contains('/'))
                    .map(str::to_owned)
            })
            .collect()
    }
}

#[test]
fn missing_paths_match() {
    let fs = |big| Model {
        files: vec![
            "/w/ws/repo/src/agent-hook.ts",
            "/w/ws/repo/src/guard.ts",
            "/w/ws/repo/README.md",
            "/w/ws/repo/lib/deep/x.ts",
        ],
        dirs: vec![
            "/w",
            "/w/ws",
            "/w/ws/repo",
            "/w/ws/repo/src",
            "/w/ws/repo/lib",
            "/w/ws/repo/lib/deep",
            "/w/ws/repo/lib/deep/target",
            "/w/ws/.tmp",
            "/elsewhere",
        ],
        big,
    };

    for case in cases("missing") {
        let scope = PathScope {
            cwd: case["cwd"].as_str().unwrap_or("/w/ws").to_owned(),
            roots: vec!["/w/ws".into(), "/w/ws/.tmp".into()],
            repos: vec!["/w/ws/repo".into()],
        };
        let got = missing_path(
            text_of(&case["path"]),
            &scope,
            &fs(usize::try_from(case["big"].as_u64().unwrap()).unwrap()),
        )
        .map_or(
            Value::Null,
            |item| json!({"cause": item.cause.as_str(), "hint": item.hint}),
        );

        assert_eq!(got, case["out"], "{}", case["path"]);
    }
}

#[test]
fn the_fixture_is_where_the_typescript_test_expects() {
    assert!(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../proto/fixtures/nudge/corpus.json")
            .exists()
    );
}
