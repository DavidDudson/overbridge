//! `review coderabbit` replayed from the goldens recorded from the TypeScript reviewer, and the run's flow over a fake host.

use std::cell::RefCell;
use std::path::Path;
use std::time::Duration;

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::coderabbit::{
    Mode, Run, auth_problem, outcome_of, review_args, severity_of, unavailable,
};
use super::coderabbit_run::{
    Exec, Host, Scope, Settings, exec_in, review, scope_of, settings_of, summary,
};

fn golden() -> Value {
    let path = format!(
        "{}/tests/golden/review-coderabbit.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).expect("the golden is recorded");

    serde_json::from_str(&text).expect("the golden is JSON")
}

fn list<'a>(golden: &'a Value, key: &str) -> &'a [Value] {
    let found = golden
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);

    assert_ne!(found.len(), 0, "the golden has no `{key}` cases");

    found
}

fn strings(case: &Value, key: &str) -> Vec<String> {
    let found = case
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);

    found
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn text<'a>(case: &'a Value, key: &str) -> &'a str {
    case.get(key).and_then(Value::as_str).unwrap_or_default()
}

#[test]
fn outcomes_match_the_typescript_reviewer() {
    let golden = golden();

    for case in list(&golden, "outcomes") {
        let got = outcome_of(&Run {
            exit: case.get("exit").and_then(Value::as_i64).unwrap_or_default(),
            timed_out: case
                .get("timedOut")
                .and_then(Value::as_bool)
                .unwrap_or_default(),
            seconds: case
                .get("seconds")
                .and_then(Value::as_f64)
                .unwrap_or_default(),
            stdout: text(case, "stdout"),
            stderr: text(case, "stderr"),
            root: text(case, "root"),
            timeout_seconds: case
                .get("timeoutSeconds")
                .and_then(Value::as_u64)
                .and_then(|seconds| u32::try_from(seconds).ok())
                .unwrap_or_default(),
        });

        assert_eq!(Some(&got), case.get("out"), "{}", text(case, "name"));
    }
}

#[test]
fn auth_severity_and_unavailable_match_the_typescript_reviewer() {
    let golden = golden();

    for case in list(&golden, "auth") {
        let got = auth_problem(
            case.get("exit").and_then(Value::as_i64).unwrap_or_default(),
            text(case, "stdout"),
        );

        assert_eq!(
            Some(&got.map_or(Value::Null, Value::from)),
            case.get("out"),
            "{case}"
        );
    }

    for case in list(&golden, "severity") {
        assert_eq!(
            json!(severity_of(text(case, "word"))),
            case["out"],
            "{case}"
        );
    }

    for case in list(&golden, "unavailable") {
        let required = case
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or_default();

        assert_eq!(
            Some(&unavailable(text(case, "reason"), required)),
            case.get("out")
        );
    }
}

#[test]
fn args_match_the_typescript_reviewer() {
    let golden = golden();

    for case in list(&golden, "args") {
        let mode = if text(case, "mode") == "working-tree" {
            Mode::WorkingTree
        } else {
            Mode::Branch
        };
        let flags = strings(case, "flags");
        let want = strings(case, "out");

        assert_eq!(review_args(mode, text(case, "baseCommit"), &flags), want);
    }
}

fn settings(enabled: Option<bool>, timeout_seconds: u32) -> Settings {
    Settings {
        enabled,
        flags: vec!["--x".to_owned()],
        timeout_seconds,
    }
}

fn scope(mode: Mode) -> Scope {
    Scope {
        mode,
        base: "origin/main".to_owned(),
    }
}

fn exec(exit: i64, stdout: &str) -> Exec {
    Exec {
        exit,
        timed_out: false,
        stdout: stdout.to_owned(),
        stderr: String::new(),
    }
}

const COMPLETE: &str = "{\"type\":\"complete\",\"outcome\":\"ok\"}\n";

/// What a `review` call did: the result, and each program run with its limit.
struct Seen {
    result: Value,
    calls: Vec<(Vec<String>, Duration)>,
}

/// The machine a `review` call runs on: by default the CLI is installed, signed in, and finishes cleanly.
struct World {
    settings: Settings,
    mode: Mode,
    installed: bool,
    auth: Result<Exec, String>,
    reviewed: Result<Exec, String>,
    base: Option<&'static str>,
}

impl World {
    fn new() -> Self {
        Self {
            settings: settings(None, 60),
            mode: Mode::Branch,
            installed: true,
            auth: Ok(exec(0, COMPLETE)),
            reviewed: Ok(exec(0, COMPLETE)),
            base: Some("abc"),
        }
    }

    fn run(&self) -> Seen {
        let calls = RefCell::new(Vec::new());
        let has = |_: &str| self.installed;
        let go = |argv: &[String], limit: Duration| {
            calls.borrow_mut().push((argv.to_vec(), limit));

            let wanted = if argv.get(1).map(String::as_str) == Some("auth") {
                &self.auth
            } else {
                &self.reviewed
            };

            wanted
                .as_ref()
                .map(|done| exec(done.exit, &done.stdout))
                .map_err(Clone::clone)
        };
        let merge_base = |_: &str| self.base.map(str::to_owned);
        let seconds = || 0.0;
        let host = Host {
            installed: &has,
            exec: &go,
            merge_base: &merge_base,
            seconds: &seconds,
        };
        let result = review(&self.settings, &scope(self.mode), "/repo", &host).result;

        Seen {
            result,
            calls: calls.into_inner(),
        }
    }
}

fn status_and_reason(seen: &Seen) -> (Value, Value) {
    (
        seen.result.get("status").cloned().unwrap_or(Value::Null),
        seen.result.get("reason").cloned().unwrap_or(Value::Null),
    )
}

#[test]
fn a_missing_cli_is_skipped_and_never_clean() {
    let seen = World {
        installed: false,
        ..World::new()
    }
    .run();

    assert_eq!(seen.result.get("status"), Some(&json!("skipped")));
    assert_eq!(seen.result.get("inScope"), Some(&json!(false)));
    assert_eq!(seen.calls.len(), 0);
}

#[test]
fn a_required_cli_that_is_missing_fails() {
    let seen = World {
        installed: false,
        settings: settings(Some(true), 60),
        ..World::new()
    }
    .run();

    assert_eq!(seen.result.get("status"), Some(&json!("failed")));
    assert_eq!(seen.result.get("inScope"), Some(&json!(true)));
}

#[test]
fn a_refused_login_stops_before_the_review() {
    let seen = World {
        auth: Ok(exec(1, "no")),
        ..World::new()
    }
    .run();

    assert_eq!(seen.result.get("status"), Some(&json!("skipped")));
    assert_eq!(seen.calls.len(), 1);
}

#[test]
fn an_auth_check_that_cannot_run_lets_the_review_decide() {
    let seen = World {
        auth: Err("boom".to_owned()),
        ..World::new()
    }
    .run();

    assert_eq!(seen.result.get("status"), Some(&json!("ok")));
    assert_eq!(seen.calls.len(), 2);
}

#[test]
fn an_unknown_merge_base_fails_the_review() {
    let seen = World {
        base: None,
        ..World::new()
    }
    .run();

    assert_eq!(
        status_and_reason(&seen),
        (
            json!("failed"),
            json!("git merge-base origin/main HEAD failed, so the review scope is unknown")
        )
    );
}

#[test]
fn a_review_that_cannot_start_fails_with_the_reason() {
    let seen = World {
        reviewed: Err("no such file".to_owned()),
        ..World::new()
    }
    .run();

    assert_eq!(
        status_and_reason(&seen),
        (
            json!("failed"),
            json!("could not start coderabbit: no such file")
        )
    );
}

#[test]
fn the_review_gets_the_scope_flags_and_configured_limit() {
    let branch = World {
        settings: settings(None, 90),
        ..World::new()
    }
    .run();
    let tree = World {
        settings: settings(None, 90),
        mode: Mode::WorkingTree,
        ..World::new()
    }
    .run();
    let last = |seen: &Seen| seen.calls.last().cloned().unwrap_or_default();

    assert_eq!(branch.result.get("status"), Some(&json!("ok")));
    assert_eq!(
        last(&branch),
        (
            [
                "coderabbit",
                "review",
                "--agent",
                "--committed",
                "--base-commit",
                "abc",
                "--x"
            ]
            .map(str::to_owned)
            .to_vec(),
            Duration::from_secs(90)
        )
    );
    assert_eq!(
        last(&tree).0,
        [
            "coderabbit",
            "review",
            "--agent",
            "--uncommitted",
            "--include-untracked",
            "--base-commit",
            "abc",
            "--x"
        ]
        .map(str::to_owned)
        .to_vec()
    );
}

#[test]
fn the_summary_names_status_count_file_and_reason() {
    let result = json!({"status": "failed", "reason": "boom", "findings": [1, 2]});

    assert_eq!(
        summary(&result, Path::new("/d/coderabbit-cli.json")),
        r#"{"status":"failed","findings":2,"file":"/d/coderabbit-cli.json","reason":"boom"}"#
    );
}

#[test]
fn settings_read_the_config_block_with_defaults() {
    let set = settings_of(
        &json!({"coderabbit": {"enabled": true, "flags": ["--a", 3, "--b"], "timeoutSeconds": 90}}),
    );
    let none = settings_of(&json!({}));

    assert_eq!(
        (set.enabled, set.flags, set.timeout_seconds),
        (Some(true), vec!["--a".to_owned(), "--b".to_owned()], 90)
    );
    assert_eq!(
        (none.enabled, none.flags, none.timeout_seconds),
        (None, Vec::<String>::new(), 300)
    );
    assert_eq!(
        settings_of(&json!({"coderabbit": {"enabled": "auto"}})).enabled,
        None
    );
}

#[test]
fn the_scope_comes_from_the_plan() {
    let tree = scope_of(r#"{"scope": {"base": "origin/dev", "mode": "working-tree"}}"#);
    let branch = scope_of(r#"{"scope": {"base": "main", "mode": "branch"}}"#);

    assert_eq!(
        tree.map(|found| (found.mode == Mode::WorkingTree, found.base)),
        Some((true, "origin/dev".to_owned()))
    );
    assert_eq!(
        branch.map(|found| (found.mode == Mode::Branch, found.base)),
        Some((true, "main".to_owned()))
    );
    assert!(scope_of(r#"{"scope": {"mode": "branch"}}"#).is_none());
    assert!(scope_of("not json").is_none());
}

#[test]
fn a_child_past_its_limit_is_killed_with_what_it_started() {
    let argv = ["sh", "-c", "echo before; sleep 30 & sleep 30"].map(str::to_owned);
    let done = exec_in(Path::new("/"), &argv, Duration::from_millis(300)).expect("sh starts");

    assert!(done.timed_out);
    assert_eq!(done.stdout, "before\n");
}

#[test]
fn a_child_that_finishes_reports_its_exit_and_output() {
    let argv = ["sh", "-c", "echo out; echo err >&2; exit 3"].map(str::to_owned);
    let done = exec_in(Path::new("/"), &argv, Duration::from_secs(10)).expect("sh starts");

    assert_eq!(
        (
            done.exit,
            done.timed_out,
            done.stdout.as_str(),
            done.stderr.as_str()
        ),
        (3, false, "out\n", "err\n")
    );
}
