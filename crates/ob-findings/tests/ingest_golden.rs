//! Replays `golden/ingest.json` (recorded from the removed TypeScript `threadFindings`; new cases are written by hand): the reply and the lines stored.

use std::error::Error;
use std::fs;

use ob_findings::{Context, Env, Reply, ingest_record, ingest_request};
use pretty_assertions::assert_eq;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    context: Value,
    stdout: String,
    file: String,
}

type Res<T> = Result<T, Box<dyn Error>>;

const NOW_MS: u64 = 1_797_000_000_000;

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|word| (*word).to_owned()).collect()
}

const fn env_in<'path>(meta: &'path std::path::Path, name: Option<&'path str>) -> Env<'path> {
    Env {
        meta,
        name,
        now_ms: NOW_MS,
    }
}

#[test]
fn every_case_is_what_the_typescript_command_stored() -> Res<()> {
    let cases: Vec<Case> = serde_json::from_str(&fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/ingest.json"
    ))?)?;

    assert_eq!(cases.len(), 7, "a case was added or lost");

    for case in cases {
        let dir = tempfile::tempdir()?;
        let env = env_in(dir.path(), Some("w"));
        let printed = case.context.to_string();
        let context = Context {
            code: 0,
            stdout: &printed,
            stderr: "",
        };
        let file = dir.path().join("findings/w.jsonl");

        let first = ingest_record(&context, &env);

        assert_eq!(
            first,
            Reply {
                code: 0,
                stdout: case.stdout.clone(),
                stderr: String::new()
            },
            "{}",
            case.name
        );
        assert_eq!(
            fs::read_to_string(&file).unwrap_or_default(),
            case.file,
            "{}: file",
            case.name
        );

        // reading the PR again records nothing new and says the same
        assert_eq!(ingest_record(&context, &env), first, "{}: again", case.name);
        assert_eq!(
            fs::read_to_string(&file).unwrap_or_default(),
            case.file,
            "{}: file after a second read",
            case.name
        );
    }

    Ok(())
}

#[test]
fn the_pr_is_read_with_the_words_it_was_asked_with() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let env = env_in(dir.path(), Some("w"));
    let table: [(&[&str], &[&str]); 3] = [
        (
            &["findings", "ingest"],
            &["pr", "context", "--full", "--json"],
        ),
        (
            &["findings", "ingest", "web", "--pr", "7", "--fresh"],
            &[
                "pr", "context", "web", "--pr", "7", "--fresh", "--full", "--json",
            ],
        ),
        (
            &["findings", "ingest", "--pr=9"],
            &["pr", "context", "--pr", "9", "--full", "--json"],
        ),
    ];

    for (given, want) in table {
        assert_eq!(
            ingest_request(&words(given), &env),
            Some(Ok(words(want))),
            "{given:?}"
        );
    }
}

#[test]
fn a_bad_call_ends_before_any_read() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let table: [(&[&str], Option<&str>, &str); 4] = [
        (
            &["findings", "ingest", "a", "b"],
            Some("w"),
            "overbridge: usage: overbridge findings ingest [<repo>] [--pr <n>] [--fresh]\n",
        ),
        (
            &["findings", "ingest", "--json"],
            Some("w"),
            "overbridge: Unknown option '--json'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--json\"\n",
        ),
        (
            &["findings", "ingest"],
            None,
            "overbridge: findings runs in a workspace\n",
        ),
        (
            &["findings", "ingest", "--pr"],
            Some("w"),
            "overbridge: Option '--pr <value>' argument missing\n",
        ),
    ];

    for (given, name, stderr) in table {
        assert_eq!(
            ingest_request(&words(given), &env_in(dir.path(), name)),
            Some(Err(Reply {
                code: 1,
                stdout: String::new(),
                stderr: stderr.to_owned()
            })),
            "{given:?}"
        );
    }
    assert_eq!(
        ingest_request(&words(&["findings", "ls"]), &env_in(dir.path(), Some("w"))),
        None
    );
}

#[test]
fn a_context_that_did_not_read_is_the_failure() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let env = env_in(dir.path(), Some("w"));
    let failed = Context {
        code: 1,
        stdout: "",
        stderr: "no context for o/r#7: rate limit reached\n",
    };

    assert_eq!(
        ingest_record(&failed, &env),
        Reply {
            code: 1,
            stdout: String::new(),
            stderr: "overbridge: no context for o/r#7: rate limit reached\n".to_owned()
        }
    );
    assert!(!dir.path().join("findings").exists());
}

#[test]
fn a_second_read_adds_only_the_new_thread() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let env = env_in(dir.path(), Some("w"));
    let thread = |id: &str, body: &str| {
        serde_json::json!({"id": id, "path": "a.ts", "line": 1, "bot": true,
            "comments": [{"author": "copilot-pull-request-reviewer[bot]", "bot": true, "body": body}]})
    };
    let read = |threads: Vec<Value>| {
        let printed = serde_json::json!({"pr": "o/r#1", "threads": threads}).to_string();

        ingest_record(
            &Context {
                code: 0,
                stdout: &printed,
                stderr: "",
            },
            &env,
        )
    };

    assert_eq!(read(vec![thread("T1", "first")]).code, 0);
    let second = read(vec![thread("T1", "first"), thread("T2", "second")]);

    assert!(
        second.stdout.starts_with("{\"recorded\":2,"),
        "{}",
        second.stdout
    );
    let stored = fs::read_to_string(dir.path().join("findings/w.jsonl")).unwrap_or_default();

    assert_eq!(stored.lines().count(), 2, "{stored}");
}

#[test]
fn an_answer_that_is_not_a_context_records_nothing() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let env = env_in(dir.path(), Some("w"));
    let table = [
        (
            "not json",
            "overbridge: no PR context: not JSON (expected ident at line 1 column 2)\n",
        ),
        ("{}", "overbridge: no PR context: the answer names no PR\n"),
        (
            r#"{"pr":"o/r"}"#,
            "overbridge: no PR context: the answer names no PR\n",
        ),
        (
            r#"{"pr":"o/r#x"}"#,
            "overbridge: no PR context: the answer names no PR\n",
        ),
    ];

    for (stdout, stderr) in table {
        assert_eq!(
            ingest_record(
                &Context {
                    code: 0,
                    stdout,
                    stderr: ""
                },
                &env
            ),
            Reply {
                code: 1,
                stdout: String::new(),
                stderr: stderr.to_owned()
            },
            "{stdout}"
        );
    }
    assert!(!dir.path().join("findings").exists());
}
