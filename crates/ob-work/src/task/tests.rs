use ob_cli::Env;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::run;
use crate::{Exit, Io};

fn root() -> (tempfile::TempDir, Env) {
    let dir = tempfile::tempdir().expect("tempdir");
    let meta = dir.path().join(".overbridge");
    std::fs::create_dir_all(&meta).expect("meta");
    std::fs::write(
        meta.join("state.json"),
        r#"{"version":1,"workspaces":{"w":{"repos":{},"later":true}}}"#,
    )
    .expect("state");
    let env = Env {
        root: dir.path().to_path_buf(),
        cwd: dir.path().to_path_buf(),
        name: Some("w".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    (dir, env)
}

fn go(env: &Env, args: &[&str]) -> (Exit, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run(
        env,
        args,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );
    let text = |bytes| String::from_utf8(bytes).expect("utf8");

    (exit, text(out), text(err))
}

fn state(dir: &tempfile::TempDir) -> Value {
    let text = std::fs::read_to_string(dir.path().join(".overbridge/state.json")).expect("state");

    serde_json::from_str(&text).expect("json")
}

#[test]
fn an_added_task_is_kept_in_the_workspace_record() {
    let (dir, env) = root();

    let added = go(&env, &["add", "--kind", "ac", "--", "--json", "works"]);

    assert_eq!(added, (Exit::Code(0), "1\n".to_owned(), String::new()));
    assert_eq!(
        state(&dir)["workspaces"]["w"],
        json!({"repos": {}, "later": true, "tasks": [
            {"id": 1, "title": "--json works", "kind": "ac", "created": "1970-01-01T00:00:00.000Z"}
        ]})
    );
}

#[test]
fn a_refused_command_writes_nothing() {
    let (dir, env) = root();
    let before = state(&dir);

    for args in [
        &["add", "x", "--kind", "chore"][..],
        &["add", "x", "--after", "4"],
        &["resolve", "1", "finished"],
        &["start", "one"],
        &["add", "x", "--note", "n"],
    ] {
        let (exit, _, err) = go(&env, args);

        assert_eq!(exit, Exit::Code(1), "{args:?}");
        assert!(err.starts_with("overbridge: "), "{err}");
    }
    assert_eq!(state(&dir), before);
}

#[test]
fn every_repeat_of_after_is_a_dependency() {
    let (dir, env) = root();
    go(&env, &["add", "a"]);
    go(&env, &["add", "b"]);

    go(&env, &["add", "c", "--after", "1", "--after", "2"]);

    assert_eq!(
        state(&dir)["workspaces"]["w"]["tasks"][2]["after"],
        json!([1, 2])
    );
}

#[test]
fn a_task_change_never_cuts_a_full_history_file() {
    let (dir, env) = root();
    let file = dir.path().join(".overbridge/history/w.jsonl");
    let old = "x".repeat(5 * 1024 * 1024) + "\nlast\n";
    std::fs::create_dir_all(dir.path().join(".overbridge/history")).expect("folder");
    std::fs::write(&file, &old).expect("seed");

    go(&env, &["add", "one"]);

    assert!(
        std::fs::read_to_string(&file)
            .expect("history")
            .starts_with(&old)
    );
}

#[test]
fn history_gets_the_counts_only_when_they_change() {
    let (dir, env) = root();

    go(&env, &["add", "secret title"]);
    go(&env, &["add", "--kind", "ac", "works"]);
    go(&env, &["add", "--after", "9", "refused"]);
    go(&env, &["start", "1"]);

    let history =
        std::fs::read_to_string(dir.path().join(".overbridge/history/w.jsonl")).expect("history");
    assert_eq!(
        history,
        concat!(
            r#"{"kind":"tasks","at":0,"counts":{"left":1,"blocked":0,"acsMet":0,"acsSkipped":0,"acsOpen":0}}"#,
            "\n",
            r#"{"kind":"tasks","at":0,"counts":{"left":1,"blocked":0,"acsMet":0,"acsSkipped":0,"acsOpen":1}}"#,
            "\n",
        )
    );
}
