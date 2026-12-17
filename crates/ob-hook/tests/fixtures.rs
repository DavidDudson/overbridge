//! Replays `proto/fixtures/hook/*.json`, frozen from the TypeScript `recordHook` and edited by hand since: for every event this binary
//! handles, the files it leaves under `.overbridge` must equal what TypeScript left, byte for byte once times and ids are masked.
//! Every other event must be routed to the TypeScript hook.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::string_slice,
    reason = "integration tests: a failed unwrap is the failure"
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ob_hook::dispatch::{Route, route};
use ob_hook::{Env, Ports, Timer, run};
use obd_client::{Client, NotifyOptions};
use pretty_assertions::assert_eq;
use serde_json::Value;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../proto/fixtures/hook");

fn now_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// The masking the fixtures were recorded with: uuids, runs of 12+ digits (times), and ISO times are masked.
fn normalize(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0;

    while index < chars.len() {
        let rest: String = chars[index..].iter().take(36).collect();

        if is_uuid(&rest) {
            out.push_str("<uuid>");
            index = index.saturating_add(36);
        } else if chars[index].is_ascii_digit() {
            let run: usize = chars[index..]
                .iter()
                .take_while(|ch| ch.is_ascii_digit())
                .count();

            if run >= 12 {
                out.push_str("<ms>");
            } else {
                out.extend(&chars[index..index.saturating_add(run)]);
            }

            index = index.saturating_add(run);
        } else {
            out.push(chars[index]);
            index = index.saturating_add(1);
        }
    }

    out
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, ch)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                ch == '-'
            } else {
                ch.is_ascii_digit() || ('a'..='f').contains(&ch)
            }
        })
}

fn snapshot(dir: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();

            if path.is_dir() {
                walk(base, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    normalize(&fs::read_to_string(&path).unwrap()),
                );
            }
        }
    }

    let mut out = BTreeMap::new();

    walk(dir, dir, &mut out);

    out
}

fn fixtures() -> Vec<(String, Value)> {
    let mut files: Vec<PathBuf> = fs::read_dir(FIXTURES)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();

    files.sort();

    files
        .into_iter()
        .map(|part| {
            (
                part.file_stem().unwrap().to_string_lossy().into_owned(),
                serde_json::from_slice(&fs::read(&part).unwrap()).unwrap(),
            )
        })
        .collect()
}

/// Record `input` in a fresh root as workspace `ws1` and return what was written and what was printed.
fn record(input: &Value) -> (BTreeMap<String, String>, Value) {
    let root = tempfile::tempdir().unwrap();
    let root_path = fs::canonicalize(root.path()).unwrap();
    let vars = |key: &str| match key {
        "OVERBRIDGE_ROOT" => Some(root_path.display().to_string()),
        "OVERBRIDGE_NAME" => Some("ws1".to_owned()),
        "OVERBRIDGE_NO_HOOK_TIMING" => Some("1".to_owned()),
        _ => None,
    };
    let env = Env::from_vars(&vars, Path::new("/nonexistent"));

    fs::create_dir_all(env.meta()).unwrap();

    let client = Client::from_env(
        vars,
        0,
        &root_path,
        vec!["true".to_owned()],
        SystemTime::now(),
    );
    let post = |_: &str| false;
    // a server that does not answer: the client claims the start and the (fake) spawn does nothing
    let notify = |ws: &str| client.notify_refresh_with(ws, &NotifyOptions::default(), |_| Ok(()));
    let spawn = |_: &str| ();

    let reply = run(
        &env,
        input,
        &Ports {
            now: &now_ms,
            post: &post,
            notify_refresh: &notify,
            spawn_refresh: &spawn,
            background: &Vec::new,
        },
        &mut Timer::start(),
    );

    (
        snapshot(&env.meta()),
        reply.map_or(Value::Null, |record| {
            serde_json::from_str(&record.to_json()).unwrap()
        }),
    )
}

#[test]
fn handled_events_write_what_typescript_wrote() {
    let mut checked = Vec::new();

    for (name, case) in fixtures() {
        let input = &case["input"];

        if route(input) == Route::Exec {
            continue;
        }

        let want: BTreeMap<String, String> = case["expect"]["files"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.as_str().unwrap().to_owned()))
            .collect();

        let (files, reply) = record(input);

        assert_eq!(files, want, "fixture {name}");
        assert_eq!(reply, case["expect"]["reply"], "fixture {name} reply");
        checked.push(name);
    }

    assert_eq!(
        checked,
        [
            "notification-idle",
            "notification-permission",
            "post-compact",
            "post-tool-use-bash-cat",
            "post-tool-use-bash-rg",
            "post-tool-use-bash",
            "post-tool-use-edit",
            "post-tool-use-failure",
            "pre-compact-manual",
            "pre-tool-use-bash",
            "pre-tool-use-read",
            "session-end",
            "session-start-resume",
            "session-start-startup",
            "stop",
            "subagent-start",
            "subagent-stop",
            "user-prompt-submit-secret",
            "user-prompt-submit-slash",
            "user-prompt-submit-watch",
            "user-prompt-submit"
        ],
        "the handled fixtures"
    );
}

#[test]
fn no_recorded_event_runs_typescript() {
    let exec: Vec<String> = fixtures()
        .into_iter()
        .filter(|(_, case)| route(&case["input"]) == Route::Exec)
        .map(|(name, _)| name)
        .collect();

    assert_eq!(exec, Vec::<String>::new());
}

#[test]
fn fixtures_cover_every_hook_event() {
    let mut recorded: Vec<String> = fixtures()
        .iter()
        .map(|(_, code)| {
            code["input"]["hook_event_name"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();

    recorded.sort();
    recorded.dedup();

    let mut want = [
        "Notification",
        "PostCompact",
        "PostToolUse",
        "PostToolUseFailure",
        "PreCompact",
        "PreToolUse",
        "SessionEnd",
        "SessionStart",
        "Stop",
        "SubagentStart",
        "SubagentStop",
        "UserPromptSubmit",
    ]
    .map(str::to_owned);

    want.sort();

    assert_eq!(recorded, want);

    for name in &recorded {
        let event: Result<ob_proto::hook::Event, _> =
            serde_json::from_value(Value::String(name.clone()));

        assert!(event.is_ok(), "{name} is not a hook::Event");
    }
}
