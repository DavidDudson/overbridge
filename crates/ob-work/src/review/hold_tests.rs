//! `review hold` against what the TypeScript CLI wrote: `tests/golden/review-hold.json`, twelve runs over one state file and one aggregate each.
//!
//! The held file's `at` is the clock, so the golden has a placeholder; the head commit is the one the recording's repository had.

use std::path::{Path, PathBuf};

use ob_cli::Env;
use pretty_assertions::assert_eq;
use serde_json::Value;

use super::hold::run;
use crate::{Exit, Io};

const NOW_MS: u64 = 1_800_000_000_000;
const NOW_ISO: &str = "2027-01-15T08:00:00.000Z";

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review-hold.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
}

/// Run `hold` for one recorded case: the exit, what it printed, and the folder it ran over.
fn hold(case: &Value, head: &str) -> (Exit, String, tempfile::TempDir, Env) {
    let dir = tempfile::tempdir().expect("temp dir");
    let root: PathBuf = dir.path().canonicalize().expect("canonical");
    let meta = root.join(".overbridge");
    let aggregate = root.join("agg");

    std::fs::create_dir_all(&meta).expect("meta");
    std::fs::create_dir_all(&aggregate).expect("aggregate folder");
    std::fs::write(
        meta.join("state.json"),
        case["stateBefore"].as_str().expect("state"),
    )
    .expect("state");

    if let Some(text) = case["agg"].as_str() {
        std::fs::write(aggregate.join("aggregate.json"), text).expect("aggregate");
    }
    let env = Env {
        cwd: root.clone(),
        root,
        name: case["ws"].as_str().map(str::to_owned),
    };
    let args = case["summary"].as_str().map_or_else(
        || vec![aggregate.to_string_lossy().into_owned()],
        |summary| {
            vec![
                aggregate.to_string_lossy().into_owned(),
                "--summary".to_owned(),
                summary.to_owned(),
            ]
        },
    );
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let head = head.to_owned();
    let exit = run(
        &env,
        &words,
        &mut Io {
            now_ms: NOW_MS,
            out: &mut out,
            err: &mut err,
        },
        &move |_: &Path| Some(head.clone()),
    );

    (exit, String::from_utf8(out).expect("utf8"), dir, env)
}

#[test]
fn every_recorded_hold_prints_and_writes_what_typescript_did() {
    let golden = golden();
    let head = golden["head"].as_str().expect("head");
    // TypeScript holds findings with a missing field, an unknown tier or a fractional line as they are; this port leaves those to it
    let left_to_typescript = ["nosuggestion", "bogus", "floatline"];

    for case in golden["cases"].as_array().expect("cases") {
        let name = case["name"].as_str().expect("name");
        let (exit, printed, _dir, env) = hold(case, head);

        if case["ok"] != true || left_to_typescript.contains(&name) {
            assert_eq!((exit, printed.as_str()), (Exit::Fallback, ""), "{name}");

            continue;
        }
        let ws = case["ws"].as_str().expect("ws");
        let written =
            std::fs::read_to_string(env.meta().join("review-held").join(format!("{ws}.json")))
                .expect("held file")
                .replace(&format!("\"at\": \"{NOW_ISO}\""), "\"at\": \"<at>\"");
        let state = std::fs::read_to_string(env.meta().join("state.json")).expect("state");

        assert_eq!(exit, Exit::Code(0), "{name}");
        assert_eq!(
            printed,
            format!("{}\n", case["out"].as_str().expect("out")),
            "{name}"
        );
        assert_eq!(Some(written.as_str()), case["heldAfter"].as_str(), "{name}");
        assert_eq!(Some(state.as_str()), case["stateAfter"].as_str(), "{name}");
    }
}

#[test]
fn a_repository_with_no_readable_head_leaves_hold_to_typescript() {
    let golden = golden();
    let case = golden["cases"]
        .as_array()
        .expect("cases")
        .first()
        .expect("a case");
    let (_exit, _printed, dir, env) = hold(case, "");
    let aggregate = dir.path().join("agg");
    let words = [aggregate.to_string_lossy().into_owned()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run(
        &env,
        &[words[0].as_str()],
        &mut Io {
            now_ms: NOW_MS,
            out: &mut out,
            err: &mut err,
        },
        &|_: &Path| None,
    );

    assert_eq!(exit, Exit::Fallback);
}
