//! State, agent-state and history record types against recorded files: every fixture must parse and write back
//! byte for byte, and a field the types do not name must survive a rewrite.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "the helpers outside #[test] functions panic on a bad fixture, as the tests do"
)]

use std::path::{Path, PathBuf};

use ob_proto::Doc;
use ob_proto::agent::{self, TurnSummary};
use ob_proto::history::HistoryRecord;
use ob_proto::state::State;
use ob_testkit::{fixture, read_json, repo_root};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde::{Serialize, de::DeserializeOwned};

#[expect(
    clippy::disallowed_methods,
    reason = "test helper: reads the checked-in fixtures"
)]
fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

fn files_in(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == ext))
        .collect();
    files.sort();
    files
}

/// `agent/<ws>.json`, not the markers and receipts that sit beside it.
fn is_agent_file(name: &str) -> bool {
    name.strip_prefix("agent/")
        .and_then(|rest| rest.strip_suffix(".json"))
        .is_some_and(|ws| !ws.contains('.') && !ws.contains('/'))
}

fn same_bytes<T: DeserializeOwned + Serialize>(text: &str, pretty: bool, what: &str) {
    let doc: Doc<T> = Doc::parse(text).unwrap_or_else(|err| panic!("{what}: {err}"));
    let out = if pretty {
        doc.to_string_pretty().unwrap()
    } else {
        doc.to_string().unwrap()
    };
    assert_eq!(out, text, "{what}");
}

#[test]
fn state_fixtures_write_back_byte_for_byte() {
    let files = files_in(&fixture("state"), "json");
    assert_eq!(files.len(), 3, "full, future, minimal");
    for path in files {
        let text = read(&path);
        let body = text.strip_suffix('\n').unwrap_or(&text);
        same_bytes::<State>(body, true, &path.display().to_string());
    }
}

#[test]
fn agent_fixtures_write_back_byte_for_byte() {
    let files = files_in(&fixture("agent"), "json");
    assert_eq!(files.len(), 6, "agent files and the turn receipt");
    for path in files {
        let text = read(&path);
        let what = path.display().to_string();
        if path.file_name().is_some_and(|name| name == "turn.json") {
            same_bytes::<TurnSummary>(&text, false, &what);
        } else {
            same_bytes::<agent::File>(&text, false, &what);
        }
    }
}

#[test]
fn every_history_kind_has_a_typed_line_and_the_rest_stay_unknown() {
    let text = read(&fixture("history").join("all-kinds.jsonl"));
    let mut kinds = Vec::new();
    let mut unknown = 0;
    for line in text.lines() {
        same_bytes::<HistoryRecord>(line, false, line);
        let record: HistoryRecord = serde_json::from_str(line).unwrap();
        if matches!(record, HistoryRecord::Unknown(_)) {
            unknown += 1;
        } else {
            kinds.push(record.kind().to_owned());
        }
    }
    kinds.sort();
    kinds.dedup();
    assert_eq!(
        kinds,
        [
            "audit",
            "check",
            "claude",
            "context",
            "denial",
            "engine-error",
            "hook",
            "job",
            "limit-sample",
            "machine-sample",
            "reclaim",
            "request",
            "review",
            "review-outcome",
            "stage",
            "subagent",
            "usage",
            "usage-sample",
        ]
    );
    assert_eq!(unknown, 1, "the warp-drive line");
}

/// Checks every line of a history file; how many there were.
fn same_history_lines(text: &str, what: &str) -> usize {
    let mut seen = 0;

    for line in text.lines() {
        same_bytes::<HistoryRecord>(line, false, what);
        seen = usize::saturating_add(seen, 1);
    }

    seen
}

#[test]
fn hook_fixtures_record_files_that_write_back_unchanged() {
    let mut checked = 0;
    for path in files_in(&fixture("hook"), "json") {
        let fx = read_json(&path).unwrap();
        let Some(files) = fx["expect"]["files"].as_object() else {
            continue;
        };
        for (name, content) in files {
            let text = content
                .as_str()
                .unwrap_or_default()
                .replace("<ms>", "1760000000000");
            let what = format!("{} {name}", path.display());
            if name.ends_with(".turn.json") {
                same_bytes::<TurnSummary>(&text, false, &what);
                checked += 1;
            } else if is_agent_file(name) {
                same_bytes::<agent::File>(&text, false, &what);
                checked += 1;
            } else if name.starts_with("history/") {
                checked += same_history_lines(&text, &what);
            }
        }
    }
    assert!(checked >= 20, "hook fixtures checked: {checked}");
}

#[rstest]
#[case::history("history")]
#[case::hook_timing("hook-timing")]
fn recorded_history_stores_write_back_unchanged(#[case] store: &str) {
    let dir = repo_root()
        .join("crates/ob-history/tests/golden/meta")
        .join(store);
    let mut lines = 0;
    for path in files_in(&dir, "jsonl") {
        for line in read(&path).lines() {
            // the stores drop a line that is not a JSON object; the goldens hold one on purpose
            if !serde_json::from_str::<serde_json::Value>(line).is_ok_and(|value| value.is_object())
            {
                continue;
            }
            same_bytes::<HistoryRecord>(line, false, &format!("{}: {line}", path.display()));
            lines = usize::saturating_add(lines, 1);
        }
    }
    assert!(lines >= 10, "{store} lines: {lines}");
}

#[test]
fn a_rewrite_keeps_fields_the_types_do_not_name_and_the_key_order() {
    let text = read(&fixture("state").join("future.json"));
    let mut doc: Doc<State> = Doc::parse(text.trim_end()).unwrap();
    let claim = doc
        .value
        .workspaces
        .get_mut("ws2")
        .and_then(|workspace| workspace.repos.get_mut("app"))
        .unwrap();
    claim.pr = Some(13);
    doc.value.watch_at = Some(5);
    let out = doc.to_string_pretty().unwrap();

    let want = text
        .replace("\"pr\": 12", "\"pr\": 13")
        .trim_end()
        .strip_suffix("\n}")
        .map(|head| format!("{head},\n  \"watchAt\": 5\n}}"))
        .unwrap();
    assert_eq!(out, want);
}

#[test]
fn an_older_reader_keeps_a_newer_writers_enum_values() {
    let doc: Doc<State> =
        Doc::parse(read(&fixture("state").join("future.json")).trim_end()).unwrap();
    let ws = &doc.value.workspaces["ws2"];
    assert_eq!(
        ws.agent.as_ref().map(ob_proto::state::AgentKind::as_str),
        Some("newagent")
    );
    assert_eq!(
        ws.iceboxed
            .as_ref()
            .map(|iceboxed| iceboxed.reason().as_str().to_owned()),
        Some("hibernating".to_owned())
    );
}

#[rstest]
#[case::wrong_shape(r#"{"kind":"claude","at":"yesterday","event":"Stop"}"#)]
#[case::missing_field(r#"{"kind":"hook","at":1,"hook":"hook","event":"Stop"}"#)]
#[case::no_kind(r#"{"at":1}"#)]
#[case::non_string_kind(r#"{"kind":5,"at":1}"#)]
fn a_line_this_build_cannot_type_is_kept_whole(#[case] line: &str) {
    same_bytes::<HistoryRecord>(line, false, line);
    let record: HistoryRecord = serde_json::from_str(line).unwrap();
    assert!(matches!(record, HistoryRecord::Unknown(_)), "{line}");
}

/// `OB_REAL_STATE=<state.json> cargo test -p ob-proto -- --ignored real_state`: a live file written back unchanged.
#[test]
#[ignore = "needs OB_REAL_STATE=<path to a state.json>"]
#[expect(
    clippy::disallowed_methods,
    reason = "opt-in check of a live file named by the environment"
)]
fn real_state_json_writes_back_unchanged() {
    let path = std::env::var("OB_REAL_STATE").expect("OB_REAL_STATE");
    let text = read(Path::new(&path));
    let body = text.strip_suffix('\n').unwrap_or(&text);
    same_bytes::<State>(body, true, &path);
}
