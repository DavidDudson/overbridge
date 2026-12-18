//! Replays what the TypeScript `overbridge request` printed for one stored world: `tests/golden/world` is the request folder it left,
//! `tests/golden/cases.json` each command run against a copy of it, with the clock fixed so a wait only moves a fake clock.

use std::cell::Cell;
use std::fs;
use std::path::Path;

use pretty_assertions::assert_eq;
use serde_json::Value;

use crate::cmd::{Facts, route};

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create the copy");
    for entry in fs::read_dir(from).expect("read the world") {
        let entry = entry.expect("world entry");
        let target = to.join(entry.file_name());

        if entry.file_type().expect("entry type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy a file");
        }
    }
}

fn words(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("a list")
        .iter()
        .map(|word| word.as_str().expect("a word").to_owned())
        .collect()
}

#[test]
fn every_recorded_command_prints_what_typescript_printed() {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let cases: Value =
        serde_json::from_str(&fs::read_to_string(golden.join("cases.json")).expect("cases file"))
            .expect("cases json");
    let start = cases["now"].as_i64().expect("start time");
    let list = cases["cases"].as_array().expect("cases");

    assert!(list.len() > 100, "the golden has {} cases", list.len());
    for case in list {
        let name = case["name"].as_str().expect("case name");
        let dir = tempfile::tempdir().expect("temp dir");
        copy_tree(&golden.join("world"), dir.path());
        let clock = Cell::new(start);
        let now = || clock.get();
        let sleep = |ms: i64| clock.set(clock.get().saturating_add(ms));
        let flag = |key: &str, otherwise: bool| case[key].as_bool().unwrap_or(otherwise);
        let facts = Facts {
            meta: dir.path(),
            ws: case["ws"].as_str(),
            now: &now,
            sleep: &sleep,
            enabled: flag("enabled", true),
            under_agent: flag("underAgent", false),
            admin: flag("admin", false),
        };
        let reply = route(&words(&case["args"]), &facts)
            .unwrap_or_else(|| panic!("{name}: left to TypeScript"))
            .unwrap_or_else(|err| panic!("{name}: {err}"));

        assert_eq!(
            (reply.code, reply.text.as_str()),
            (
                i32::try_from(case["code"].as_i64().expect("exit code")).expect("exit fits"),
                case["text"].as_str().expect("text")
            ),
            "{name}"
        );
        if let Some(after) = case["grantsAfter"].as_str() {
            let grants =
                fs::read_to_string(dir.path().join("requests/grants.json")).expect("grants after");

            assert_eq!(grants, after, "{name}: grants file");
        }
    }
}
