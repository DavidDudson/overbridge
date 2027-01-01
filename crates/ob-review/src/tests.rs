//! `review status|show|toggle` against golden output and writes: `tests/golden/review.json`, 71 show/toggle
//! runs and 16 panels.
//!
//! Answering nothing (`Exit::Code(1)`): a failing run, an id JavaScript reads but plain digits do not
//! (padding, exponent, hex, empty), and two odd plans (a persona with no string name).

use rstest::rstest;
use std::path::{Path, PathBuf};

use ob_env::Env;
use pretty_assertions::assert_eq;
use serde_json::Value;

use super::{refused, retired, run_as};
use ob_cmd::{Exit, Io};

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
}

fn words(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("a list")
        .iter()
        .map(|word| word.as_str().expect("a word").to_owned())
        .collect()
}

/// Run `review <args>`: the exit and what it printed.
fn review(env: &Env, args: &[String]) -> (Exit, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let exit = run_as(
        env,
        (
            ob_provider::registry![],
            crate::testkit::REVIEWERS,
            ob_provider_github_run::FORGE,
        ),
        &words,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
        &|| false,
    );

    (exit, String::from_utf8(out).expect("utf8"))
}

fn plain_digits(ids: &[String]) -> bool {
    ids == ["all"]
        || ids
            .iter()
            .all(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
}

/// The command line a golden run was made with.
fn args_of(case: &Value, ids: &[String]) -> Vec<String> {
    let mut args = vec![case["kind"].as_str().expect("kind").to_owned()];

    if case["kind"] == "toggle" {
        args.extend(ids.iter().cloned());
    }

    if let Some(found) = case["ws"].as_str() {
        args.extend(["--ws".to_owned(), found.to_owned()]);
    }

    match case["keep"].as_bool() {
        Some(true) => args.push("--keep".to_owned()),
        Some(false) => args.push("--drop".to_owned()),
        None => {}
    }

    args
}

/// A fresh root holding the golden state and, for `target`, the held file the run started from.
fn world(state: &str, case: &Value, target: Option<&str>) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().canonicalize().expect("canonical");
    let meta = root.join(".overbridge");

    std::fs::create_dir_all(meta.join("review-held")).expect("meta");
    std::fs::write(meta.join("state.json"), state).expect("state");

    if let (Some(target), Some(held)) = (target, case["held"].as_str()) {
        std::fs::write(
            meta.join("review-held").join(format!("{target}.json")),
            held,
        )
        .expect("held");
    }

    (dir, root)
}

fn run_case(state: &str, case: &Value) {
    let name = case["name"].as_str().map(str::to_owned);
    let target = case["ws"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| name.clone());
    let (_dir, root) = world(state, case, target.as_deref());
    let ids = words(&case["ids"]);
    let args = args_of(case, &ids);
    let toggling = case["kind"] == "toggle";
    let env = Env {
        cwd: root.clone(),
        root,
        name,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let (exit, printed) = review(&env, &args);

    if case["ok"] != true || (toggling && !plain_digits(&ids)) {
        assert_eq!((exit, printed.as_str()), (Exit::Code(1), ""), "{args:?}");

        return;
    }
    assert_eq!(exit, Exit::Code(0), "{args:?}");
    assert_eq!(
        printed,
        format!("{}\n", case["out"].as_str().expect("out")),
        "{args:?}"
    );

    if let (true, Some(target)) = (toggling, &target) {
        let after = std::fs::read_to_string(
            env.meta()
                .join("review-held")
                .join(format!("{target}.json")),
        )
        .expect("held file");

        assert_eq!(Some(after.as_str()), case["after"].as_str(), "{args:?}");
    }
}

#[test]
fn every_recorded_show_and_toggle_prints_and_writes_what_typescript_did() {
    let golden = golden();
    let state = golden["state"].to_string();

    for case in golden["cases"].as_array().expect("cases") {
        run_case(&state, case);
    }
}

#[test]
fn every_recorded_panel_prints_what_typescript_printed() {
    let golden = golden();
    let odd = ["noname", "numname"];

    for panel in golden["panels"].as_array().expect("panels") {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        let name = panel["name"].as_str().expect("name");

        for (file, body) in panel["files"].as_object().expect("files") {
            std::fs::write(root.join(file), body.as_str().expect("body")).expect("file");
        }
        let env = Env {
            cwd: root.clone(),
            root: root.clone(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (exit, printed) = review(
            &env,
            &["status".to_owned(), root.to_string_lossy().into_owned()],
        );

        if panel["ok"] != true || odd.contains(&name) {
            assert_eq!((exit, printed.as_str()), (Exit::Code(1), ""), "{name}");

            continue;
        }

        assert_eq!(exit, Exit::Code(0), "{name}");
        assert_eq!(
            printed,
            format!("{}\n", panel["out"].as_str().expect("out")),
            "{name}"
        );
    }
}

#[test]
fn a_flag_or_word_that_does_not_fit_is_left_to_typescript() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().canonicalize().expect("canonical");
    let env = Env {
        cwd: root.clone(),
        root,
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    for args in [
        vec!["show", "--bogus"],
        vec!["show", "extra"],
        vec!["show", "--ws"],
        vec!["toggle"],
        vec!["toggle", "0", "--keep", "--drop"],
        vec!["status"],
        vec!["status", "--x"],
        vec!["plan"],
    ] {
        let owned: Vec<String> = args.iter().map(|word| (*word).to_owned()).collect();

        assert_eq!(review(&env, &owned).0, Exit::Code(1), "{args:?}");
    }
}

#[rstest::rstest]
#[case::the_hold_shown("2026-01-01T00:00:00Z", Exit::Code(0), false)]
#[case::held_again_since("2025-01-01T00:00:00Z", Exit::Code(1), true)]
fn a_toggle_naming_a_hold_acts_only_on_that_hold(
    #[case] at: &str,
    #[case] want: Exit,
    #[case] kept: bool,
) {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().canonicalize().expect("canonical");
    let held = root.join(".overbridge/review-held/w.json");
    std::fs::create_dir_all(root.join(".overbridge/review-held")).expect("folder");
    std::fs::write(
        &held,
        r#"{"slug":"o/r","pr":7,"head":"abc","at":"2026-01-01T00:00:00Z","summary":"ok","findings":[{"id":1,"severity":"nit","persona":"p","file":"a.rs","line":3,"summary":"s","detail":"","suggestion":"","keep":true}]}"#,
    )
    .expect("held");
    std::fs::write(
        root.join(".overbridge/state.json"),
        r#"{"workspaces":{"w":{"repos":{},"review":{"slug":"o/r","pr":7}}}}"#,
    )
    .expect("state");
    let env = Env {
        cwd: root.clone(),
        root,
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let args = ["toggle", "1", "--drop", "--ws", "w", "--at", at].map(str::to_owned);

    assert_eq!(review(&env, &args).0, want);
    let after = std::fs::read_to_string(held).expect("held");
    assert_eq!(after.replace(' ', "").contains("\"keep\":true"), kept);
    let said = std::fs::read_to_string(env.meta().join("findings/w.jsonl")).unwrap_or_default();
    let decided = said.contains("\"by\":\"user\"") && said.contains("\"user-dropped\"");
    assert_eq!(decided, !kept, "{said}");
}

#[test]
fn under_an_agent_a_toggle_is_left_to_typescript_which_refuses_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().canonicalize().expect("canonical");
    let env = Env {
        cwd: root.clone(),
        root,
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut io = Io {
        now_ms: 0,
        out: &mut out,
        err: &mut err,
    };

    assert_eq!(
        run_as(
            &env,
            (
                ob_provider::registry![],
                crate::testkit::REVIEWERS,
                ob_provider_github_run::FORGE
            ),
            &["toggle", "0"],
            &mut io,
            &|| true
        ),
        Exit::Code(1)
    );
    assert_eq!(out, Vec::<u8>::new());
}

#[rstest]
#[case::post("post", false, true)]
#[case::approve("approve", false, true)]
#[case::toggle("toggle", false, true)]
#[case::draft("draft", true, true)]
#[case::summary("summary", false, true)]
#[case::summary_the_agent_was_asked_for("summary", true, false)]
#[case::show("show", false, false)]
#[case::ask("ask", false, false)]
fn the_next_major_leaves_a_review_to_the_window(
    #[case] verb: &str,
    #[case] agent: bool,
    #[case] wanted: bool,
) {
    assert_eq!(retired(verb, &|| agent), wanted);
}

#[rstest]
#[case::typed(true, None, true)]
#[case::an_empty_mark_is_typed(true, Some(""), true)]
#[case::before_the_next_major(false, None, false)]
#[case::run_by_the_window(true, Some("1"), false)]
fn only_a_typed_verb_under_the_next_major_is_refused(
    #[case] next_major: bool,
    #[case] from_action: Option<&str>,
    #[case] wanted: bool,
) {
    assert_eq!(
        refused(&["post", "w"], next_major, from_action, &|| false),
        wanted
    );
}

#[rstest]
#[case::syntax("{", "state.json: EOF while parsing an object at line 1 column 1\n")]
#[case::workspaces(
    r#"{"workspaces":[]}"#,
    "state.json: workspaces is an array, not a mapping\n"
)]
#[case::record(
    r#"{"workspaces":{"w":7}}"#,
    "state.json: workspaces.w is a number, not a mapping\n"
)]
fn a_damaged_state_refuses_a_review_command_and_says_why(#[case] state: &str, #[case] why: &str) {
    for args in [
        vec!["show", "--ws", "w"],
        vec!["toggle", "1", "--ws", "w"],
        vec!["draft", "--ws", "w", "--discard", "1"],
    ] {
        let (_dir, root) = world(state, &Value::Null, None);
        let env = Env {
            cwd: root.clone(),
            root,
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };
        let owned: Vec<&str> = args.clone();

        let exit = run_as(
            &env,
            (
                ob_provider::Registry::new(&[], &[]),
                crate::testkit::REVIEWERS,
                ob_provider_github_run::FORGE,
            ),
            &owned,
            &mut io,
            &|| false,
        );

        let said = String::from_utf8_lossy(&err).replace("overbridge: ", "");
        assert_eq!((exit, said.as_str()), (Exit::Code(1), why), "{args:?}");
    }
}
