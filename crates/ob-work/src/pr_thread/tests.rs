//! `pr reply|resolve` goldens: `tests/golden/pr-thread/<case>.{world.json,out}` hold the answer, `gh` calls and
//! audit records, replayed through a fake process boundary (`gh` and claims).

use ob_proto::state_view::StateError;
use ob_provider_github_actions_run::CI;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;

use ob_cli::{Env, GitCli};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::Value;

use super::facts::{Held, Op};
use super::{Host, Request, act, body_file_refusal, reply_text, run};
use crate::pr_target::Refusal;
use crate::{Exit, Io, NoServer};
use ob_ghcli::GhOut;

struct World {
    value: Value,
    calls: RefCell<Vec<Vec<String>>>,
}

impl Host for World {
    fn gh(&self, args: &[&str]) -> GhOut {
        self.calls
            .borrow_mut()
            .push(args.iter().map(|arg| (*arg).to_owned()).collect());
        let text = |side: &Value, key: &str| side[key].as_str().unwrap_or_default().to_owned();

        if args.iter().any(|arg| arg.starts_with("query=query")) {
            let read = &self.value["read"];

            return GhOut {
                ok: read["ok"].as_bool().unwrap_or(false),
                code: None,
                stdout: text(read, "stdout"),
                stderr: text(read, "stderr"),
            };
        }
        let mutation = &self.value["mutation"];

        GhOut {
            ok: mutation["ok"].as_bool().unwrap_or(false),
            code: None,
            stdout: "{}".to_owned(),
            stderr: text(mutation, "stderr"),
        }
    }

    fn held(&self, _ws: &str) -> Result<Vec<Held>, Refusal> {
        let list = |held: &Value, key: &str| held[key].as_array().cloned().unwrap_or_default();

        Ok(self.value["held"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|held| Held {
                slug: held["slug"].as_str().unwrap_or_default().to_owned(),
                prs: list(held, "prs").iter().filter_map(Value::as_u64).collect(),
                branches: list(held, "branches")
                    .iter()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect::<BTreeSet<_>>(),
            })
            .collect())
    }

    fn is_review(&self, _ws: &str) -> Result<bool, StateError> {
        Ok(self.value["review"].as_bool().unwrap_or(false))
    }

    fn refresh(&self, _slug: &str, _pr: u64) -> String {
        String::new()
    }
}

fn golden() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/pr-thread")
}

/// What the recorder wrote for the case.
fn replay(world: &Value) -> String {
    let host = World {
        value: world.clone(),
        calls: RefCell::new(Vec::new()),
    };
    let request = Request {
        ws: "ws1",
        op: if world["op"] == "reply" {
            Op::Reply
        } else {
            Op::Resolve
        },
        id: world["id"].as_str().unwrap_or_default(),
        body: world["body"].as_str(),
    };
    let mut records = Vec::new();
    let mut record = |target: &str, ok: bool, detail: Option<&str>| {
        records.push(format!(
            "record {target} ok={ok} detail={}",
            detail.unwrap_or("-")
        ));
    };
    let outcome = act(&host, &request, &mut record);
    let mut lines = vec![match &outcome {
        Ok(done) => format!("result: {}", done.message),
        Err(Refusal(why)) => format!("error: {why}"),
    }];

    lines.extend(
        host.calls
            .borrow()
            .iter()
            .map(|call| format!("call {}", serde_json::to_string(call).unwrap_or_default())),
    );
    lines.extend(records);
    if let Ok(done) = outcome {
        lines.push(format!("touched {}#{}", done.touched.0, done.touched.1));
    }

    format!("{}\n", lines.join("\n"))
}

#[test]
fn every_case_does_what_typescript_did() {
    let mut names: Vec<String> = std::fs::read_dir(golden())
        .unwrap()
        .filter_map(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_str()?
                .strip_suffix(".world.json")
                .map(str::to_owned)
        })
        .collect();

    names.sort();
    assert_eq!(
        names.len(),
        36,
        "a case went missing or was added without its golden"
    );

    for name in names {
        let world: Value = serde_json::from_str(
            &std::fs::read_to_string(golden().join(format!("{name}.world.json"))).unwrap(),
        )
        .unwrap();
        let want = std::fs::read_to_string(golden().join(format!("{name}.out"))).unwrap();

        assert_eq!(replay(&world), want, "{name}");
    }
}

#[rstest]
#[case(Op::Reply, None, Some("a reply needs text: --body or --body-file"))]
#[case(
    Op::Reply,
    Some("  \n"),
    Some("a reply needs text: --body or --body-file")
)]
#[case(Op::Resolve, None, None)]
fn a_reply_without_text_is_refused_before_github_is_called(
    #[case] op: Op,
    #[case] body: Option<&str>,
    #[case] refused: Option<&str>,
) {
    let outcome = reply_text(op, body);

    assert_eq!(
        outcome.err().map(|Refusal(why)| why),
        refused.map(str::to_owned)
    );
}

fn env_in(root: &std::path::Path, name: Option<&str>, cwd: &str) -> Env {
    Env {
        root: root.to_path_buf(),
        cwd: root.join(cwd),
        name: name.map(str::to_owned),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    }
}

fn stderr_of(env: &Env, sub: &str, args: &[&str]) -> (i32, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut io = Io {
        now_ms: 5,
        out: &mut out,
        err: &mut err,
    };
    let code = match run(
        (env, crate::testkit_bots::BOTS),
        &GitCli,
        (&NoServer, CI.runs, ob_provider_github_run::FORGE),
        (sub, args),
        &mut io,
    ) {
        Exit::Code(code) => code,
        Exit::Fallback => -1,
    };

    (code, String::from_utf8(err).unwrap())
}

const USAGE: &str = "overbridge: usage: overbridge pr reply <thread-id> (--body <text> | --body-file <file|->)\n       overbridge pr resolve <thread-id>\n";

#[rstest]
#[case("reply", &[], USAGE)]
#[case("reply", &["a", "b", "--body", "x"], USAGE)]
#[case("reply", &["a", "--body", "x", "--body-file", "f"], USAGE)]
#[case("resolve", &["a", "--body", "x"], USAGE)]
#[case("resolve", &["a", "--body-file", "-"], USAGE)]
#[case("resolve", &["a", "--pr", "3"], "overbridge: Unknown option '--pr'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--pr\"")]
#[case("reply", &["a", "--body"], "overbridge: Option '--body <value>' argument missing\n")]
#[case("reply", &["a", "--body", "x"], "overbridge: not inside a workspace. Either cd into one or pass --ws <name>\n")]
fn a_bad_command_line_is_refused_in_typescripts_words(
    #[case] sub: &str,
    #[case] args: &[&str],
    #[case] start: &str,
) {
    let root = tempfile::tempdir().unwrap();
    let (code, text) = stderr_of(&env_in(root.path(), None, ""), sub, args);

    assert_eq!(code, 1);
    assert!(text.starts_with(start), "{text}");
}

fn bound(root: &std::path::Path, state: &str) -> Env {
    std::fs::create_dir_all(root.join(".overbridge")).unwrap();
    std::fs::create_dir_all(root.join("ws1")).unwrap();
    std::fs::write(root.join(".overbridge/state.json"), state).unwrap();

    env_in(root, Some("ws1"), "ws1")
}

#[test]
fn a_review_environment_is_refused_and_the_refusal_is_in_the_history() {
    let root = tempfile::tempdir().unwrap();
    let env = bound(
        root.path(),
        r#"{"version":1,"workspaces":{"ws1":{"repos":{"app":{"branch":"feat/x"}},"review":{"pr":7}}}}"#,
    );
    let (code, text) = stderr_of(&env, "reply", &["PRRT_abc12345", "--body", "hi"]);
    let history =
        std::fs::read_to_string(root.path().join(".overbridge/history/ws1.jsonl")).unwrap();

    assert_eq!(code, 1);
    assert_eq!(
        text,
        "overbridge: this is a review environment: nothing is posted to GitHub from here. Hold the feedback. The user posts it\n"
    );
    assert_eq!(
        history,
        "{\"kind\":\"audit\",\"at\":5,\"action\":\"pr-reply\",\"target\":\"PRRT_abc12345\",\"ok\":false,\"detail\":\"this is a review environment: nothing is posted to GitHub from here. Hold the feedback. The user posts it\"}\n"
    );
}

#[test]
fn a_malformed_id_is_refused_and_logged_without_calling_github() {
    let root = tempfile::tempdir().unwrap();
    let env = bound(
        root.path(),
        r#"{"version":1,"workspaces":{"ws1":{"repos":{"app":{"branch":"feat/x"}}}}}"#,
    );
    let (code, text) = stderr_of(&env, "resolve", &["not an id"]);
    let history =
        std::fs::read_to_string(root.path().join(".overbridge/history/ws1.jsonl")).unwrap();

    assert_eq!(code, 1);
    assert!(text.contains("expected a review thread id"), "{text}");
    assert!(
        history.contains(r#""action":"pr-resolve","target":"not an id","ok":false"#),
        "{history}"
    );
}

#[test]
fn a_body_file_outside_the_workspace_is_refused_unread_and_unlogged() {
    let root = tempfile::tempdir().unwrap();
    let env = bound(
        root.path(),
        r#"{"version":1,"workspaces":{"ws1":{"repos":{"app":{"branch":"feat/x"}}}}}"#,
    );
    let secret = root.path().join("secret.txt");

    std::fs::write(&secret, "token").unwrap();
    let (code, text) = stderr_of(
        &env,
        "reply",
        &[
            "PRRT_abc12345",
            "--body-file",
            &secret.display().to_string(),
        ],
    );

    assert_eq!(code, 1);
    assert!(text.contains("--body-file must be inside"), "{text}");
    assert!(!root.path().join(".overbridge/history").exists());
}

#[test]
fn an_unknown_workspace_is_refused_before_anything_is_recorded() {
    let root = tempfile::tempdir().unwrap();
    let env = bound(root.path(), r#"{"version":1,"workspaces":{}}"#);
    let (code, text) = stderr_of(&env, "resolve", &["PRRT_abc12345"]);

    assert_eq!(
        (code, text.as_str()),
        (1, "overbridge: no workspace 'ws1'\n")
    );
    assert!(!root.path().join(".overbridge/history").exists());
}

#[test]
fn a_registered_repo_named_reply_keeps_pr_reply_for_the_record_command() {
    let root = tempfile::tempdir().unwrap();
    let env = env_in(root.path(), None, "");

    assert!(!super::shadowed(&env, "reply"));
    std::fs::write(
        root.path().join("repos.toml"),
        "[repos.reply]\nurl = \"git@github.com:o/reply.git\"\n",
    )
    .unwrap();
    assert_eq!(
        (
            super::shadowed(&env, "reply"),
            super::shadowed(&env, "resolve")
        ),
        (true, false)
    );
}

#[test]
fn a_body_file_is_read_only_from_the_workspace_or_its_scratch_folder() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().canonicalize().unwrap();
    let env = env_in(&home, Some("bf1"), "bf1");
    let scratch = home.join(".overbridge/tmp/bf1");

    for dir in [home.join("bf1"), scratch.clone(), home.join("other")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(home.join("bf1/reply.md"), "hi").unwrap();
    std::fs::write(scratch.join("reply.md"), "hi").unwrap();
    std::fs::write(home.join("other/secret"), "s").unwrap();
    std::os::unix::fs::symlink(home.join("other/secret"), home.join("bf1/link")).unwrap();
    let check =
        |path: &std::path::Path| body_file_refusal(&env, "bf1", &path.display().to_string());
    let outside = "--body-file must be inside this workspace's folder or its scratch folder. ";

    assert_eq!(check(&home.join("bf1/reply.md")), None);
    assert_eq!(check(&scratch.join("reply.md")), None);
    for path in [
        home.join("other/secret"),
        home.join("bf1/link"),
        "/etc/passwd".into(),
    ] {
        assert_eq!(
            check(&path),
            Some(format!("{outside}{} is not", path.display()))
        );
    }
    assert_eq!(
        check(&home.join("bf1/missing")),
        Some(format!("{}/bf1/missing cannot be read", home.display()))
    );
    assert_eq!(
        check(&home.join("bf1")),
        Some(format!("{}/bf1 is not a file", home.display()))
    );
}
