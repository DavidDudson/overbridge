//! Replays `proto/fixtures/nudge/corpus.json`, recorded from the TypeScript nudges by `tools/nudge-corpus.ts`: every case must give the same value here,
//! advice text included. Regenerate with `just rust-nudge-corpus` after a deliberate change to the TypeScript, with the port in step.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_shellview::shell_view;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use crate::comments::added_comments;
use crate::missing_path::{PathFs, PathScope, missing_path, nearest};
use crate::read_nudge::{
    ReadDeps, ReadState, cd_advice, paths_in_output, read_advice_for, scan, segments,
};
use crate::repl_chain::chain_advice_for;
use crate::zero_comments::zero_comments_advice;

const CORPUS: &str = include_str!("../../../proto/fixtures/nudge/corpus.json");

fn cases(section: &str) -> Vec<Value> {
    let corpus: Value = serde_json::from_str(CORPUS).unwrap();

    corpus[section].as_array().unwrap().clone()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| s(x).to_owned())
        .collect()
}

fn opt(text: Option<String>) -> Value {
    text.map_or(Value::Null, Value::from)
}

#[test]
fn read_scans_match() {
    let all = cases("read");

    assert!(all.len() > 500);

    for c in &all {
        let got = scan(
            &shell_view(s(&c["cmd"])),
            &strings(&c["prior"]),
            &strings(&c["output"]),
        );

        assert_eq!(
            json!({"advice": opt(got.advice), "searched": got.searched, "ran": got.ran}),
            c["out"],
            "{} after {} printing {}",
            c["cmd"],
            c["prior"],
            c["output"]
        );
    }
}

#[test]
fn output_paths_match() {
    for c in cases("read") {
        let stdout = c["output"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| format!("{}:1:x", s(p)))
            .collect::<Vec<_>>()
            .join("\n");

        assert_eq!(paths_in_output(&stdout), strings(&c["output"]), "{stdout}");
    }
}

#[test]
fn cd_advice_matches() {
    for c in cases("cd") {
        assert_eq!(
            opt(cd_advice(&shell_view(s(&c["cmd"])), s(&c["cwd"]))),
            c["out"],
            "{}",
            c["cmd"]
        );
    }
}

#[test]
fn segments_match() {
    for c in cases("segments") {
        assert_eq!(json!(segments(s(&c["cmd"]))), c["out"], "{}", c["cmd"]);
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
    for c in cases("store") {
        let mem = Mem {
            state: RefCell::new(None),
            now: Cell::new(0),
        };
        let out: Vec<Value> = c["run"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| {
                mem.now.set(step["at"].as_u64().unwrap());

                opt(read_advice_for(
                    &shell_view(s(&step["cmd"])),
                    s(&step["stdout"]),
                    &mem,
                ))
            })
            .collect();
        let state = mem
            .state
            .borrow()
            .as_ref()
            .map_or(Value::Null, ReadState::to_json);

        assert_eq!(Value::from(out), c["out"], "{}", c["run"]);
        assert_eq!(state, c["state"], "{}", c["run"]);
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

    for (n, c) in cases("chain").iter().enumerate() {
        let dir = tmp.path().join(format!("chain{n}"));
        let out: Vec<Value> = c["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| {
                let ahead = op["ahead"].as_u64().unwrap_or(0);

                opt(chain_advice_for(
                    s(&op["event"]),
                    op["tool"].as_str(),
                    &dir,
                    "w",
                    now_ms() + ahead,
                ))
            })
            .collect();
        let size = fs::metadata(dir.join("w.chain")).map_or(Value::Null, |m| json!(m.len()));

        assert_eq!(Value::from(out), c["out"], "{}", c["ops"]);
        assert_eq!(size, c["size"], "{}", c["ops"]);
    }
}

#[test]
fn comments_match() {
    for c in cases("comments") {
        let got = added_comments(s(&c["path"]), s(&c["patch"]));
        let comments: Vec<Value> = got
            .comments
            .iter()
            .map(|x| json!({"line": x.line, "text": x.text}))
            .collect();

        assert_eq!(
            json!({"comments": comments, "docs": got.docs}),
            c["out"],
            "{} {}",
            c["path"],
            c["patch"]
        );
    }
}

#[test]
fn zero_comments_match() {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let text = root.display().to_string();

    for (n, c) in cases("zero").iter().enumerate() {
        let meta = root.join(format!("zero{n}"));

        fs::create_dir_all(meta.join("agent")).unwrap();

        let out: Vec<Value> = c["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| {
                if op["marker"] == true {
                    fs::write(meta.join("agent/w.zero-comments"), "").unwrap();
                }

                if op["clear"] == true {
                    drop(fs::remove_file(meta.join("agent/w.zero-comments.seen.json")));
                }

                let path = format!("{text}/w/{}", s(&op["rel"]));
                let added = op["added"].as_array().unwrap();
                let mut lines = vec![json!(" keep")];

                lines.extend(added.iter().map(|a| json!(format!("+{}", s(a)))));

                let mut input = json!({
                    "tool_name": op["tool"].as_str().unwrap_or("Edit"),
                    "tool_use_id": op["id"].as_str().unwrap_or(""),
                    "tool_input": {"file_path": path},
                });

                if op["noResponse"] != true {
                    input["tool_response"] = json!({"filePath": path, "structuredPatch": [{"oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 1 + added.len(), "lines": lines}]});
                }

                opt(zero_comments_advice(&root, &meta, "w", &input).map(|t| t.replace(&text, "<root>")))
            })
            .collect();

        assert_eq!(Value::from(out), c["out"], "{}", c["ops"]);
    }
}

#[test]
fn nearest_names_match() {
    for c in cases("nearest") {
        let entries = strings(&c["entries"]);

        assert_eq!(
            opt(nearest(s(&c["name"]), &entries).map(str::to_owned)),
            c["out"],
            "{}",
            c["name"]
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
            .map(|p| (*p).to_owned())
            .chain((0..self.big).map(|i| format!("/w/ws/repo/big/f{i}.txt")))
            .collect()
    }
}

impl PathFs for Model {
    fn exists(&self, path: &str) -> bool {
        self.all().iter().any(|p| p == path) || (self.big > 0 && path == "/w/ws/repo/big")
    }

    fn list(&self, path: &str) -> Vec<String> {
        let prefix = format!("{path}/");

        self.all()
            .iter()
            .filter_map(|f| {
                f.strip_prefix(&prefix)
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
            "/w/ws/.tmp",
            "/elsewhere",
        ],
        big,
    };

    for c in cases("missing") {
        let scope = PathScope {
            cwd: c["cwd"].as_str().unwrap_or("/w/ws").to_owned(),
            roots: vec!["/w/ws".into(), "/w/ws/.tmp".into()],
            repos: vec!["/w/ws/repo".into()],
        };
        let got = missing_path(
            s(&c["path"]),
            &scope,
            &fs(usize::try_from(c["big"].as_u64().unwrap()).unwrap()),
        )
        .map_or(
            Value::Null,
            |m| json!({"cause": m.cause.as_str(), "hint": m.hint}),
        );

        assert_eq!(got, c["out"], "{}", c["path"]);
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
