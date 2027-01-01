//! `tests/golden/world` is a stored request folder and `tests/golden/cases.json` the commands run against a copy of it.
//! The clock is fixed, so a wait only moves a fake clock.

use std::cell::Cell;
use std::fs;
use std::path::Path;

use pretty_assertions::assert_eq;
use serde_json::Value;

use crate::cmd::route;
use crate::reply::Facts;
use crate::run::{ExecInput, RequestEnv, RunCtx, Watch};
use crate::store::{Finished, Limits};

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

fn json_lines(path: &Path) -> Value {
    Value::Array(
        fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_str(line).expect("a json line"))
            .collect(),
    )
}

fn world_after(meta: &Path, original: &Path) -> Value {
    let mut requests = serde_json::Map::new();
    for entry in fs::read_dir(meta.join("requests")).expect("requests dir") {
        let name = entry
            .expect("entry")
            .file_name()
            .into_string()
            .expect("name");

        if Path::new(&name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            && name != "grants.json"
        {
            let text = fs::read_to_string(meta.join("requests").join(&name)).expect("file");

            if fs::read_to_string(original.join("requests").join(&name))
                .ok()
                .as_deref()
                == Some(text.as_str())
            {
                continue;
            }

            requests.insert(
                name,
                serde_json::from_str(&text)
                    .unwrap_or_else(|_| Value::String("unparsable".to_owned())),
            );
        }
    }
    let mut history = serde_json::Map::new();
    for entry in fs::read_dir(meta.join("history")).into_iter().flatten() {
        let path = entry.expect("entry").path();

        history.insert(
            path.file_name()
                .and_then(|name| name.to_str())
                .expect("name")
                .to_owned(),
            json_lines(&path),
        );
    }

    serde_json::json!({
        "requests": requests,
        "audit": json_lines(&meta.join("requests/audit.jsonl")),
        "history": history,
    })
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
        let answer = case["answer"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let said_yes = |_: &str| answer == "y";
        let no_env = |_: &str| None;
        let no_real = |path: &str| path.to_owned();
        let no_exec = |_: &ExecInput, _: Watch<'_>| -> Finished {
            panic!("a recorded command ran a program")
        };
        let no_keys = |_: &str, _: &str, _: &RequestEnv| -> Vec<String> { Vec::new() };
        let runner = RunCtx {
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
            root: "/unused",
            meta: dir.path(),
            home: "/unused",
            env: &no_env,
            real: &no_real,
            pass_env: &[],
            output_bytes: 65_536,
            grant_ms: 0,
            cwd: "/unused",
            limits: Limits {
                max_pending: 3,
                expiry_ms: 600_000,
                max_per_hour: 20,
            },
            timeout_seconds: 120,
            allow: &[],
            new_id: &|| String::new(),
            exec: &no_exec,
            config_keys: &no_keys,
        };
        let confirm: &dyn Fn(&str) -> bool = &said_yes;
        let flag = |key: &str, otherwise: bool| case[key].as_bool().unwrap_or(otherwise);
        let facts = Facts {
            meta: dir.path(),
            ws: case["ws"].as_str(),
            now: &now,
            sleep: &sleep,
            enabled: flag("enabled", true),
            under_agent: flag("underAgent", false),
            admin: flag("admin", false),
            confirm: flag("interactive", false).then_some(confirm),
            runner: &runner,
        };
        let reply =
            route(&words(&case["args"]), &facts).unwrap_or_else(|err| panic!("{name}: {err}"));

        assert_eq!(
            (reply.code, reply.text.as_str()),
            (
                i32::try_from(case["code"].as_i64().expect("exit code")).expect("exit fits"),
                case["text"].as_str().expect("text")
            ),
            "{name}"
        );
        let then = &case["then"];
        if !then.is_null() {
            let next =
                route(&words(&then["args"]), &facts).unwrap_or_else(|err| panic!("{name}: {err}"));

            assert_eq!(
                (i64::from(next.code), next.text.as_str()),
                (
                    then["code"].as_i64().expect("exit code"),
                    then["text"].as_str().expect("text")
                ),
                "{name}: then"
            );
        }
        if !case["after"].is_null() {
            assert_eq!(
                world_after(dir.path(), &golden.join("world")),
                case["after"],
                "{name}: files after"
            );
        }
        if let Some(after) = case["grantsAfter"].as_str() {
            let grants =
                fs::read_to_string(dir.path().join("requests/grants.json")).expect("grants after");

            assert_eq!(grants, after, "{name}: grants file");
        }
    }
}
