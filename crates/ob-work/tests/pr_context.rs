//! `overbridge pr context` end to end: a workspace that claims PR 7 on a real worktree and a fake server that answers `GET /pr-context`.

#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside a #[test] fn: a failure should abort the test with the error"
)]

use ob_provider_github_actions_run::CI;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use ob_cli::Env;
use ob_work::{Exit, Io, Server, run_with};
use pretty_assertions::assert_eq;

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

/// A server that answers `GET` with one canned reply and records the paths asked.
struct Canned {
    reply: Option<(u16, String)>,
    asked: Mutex<Vec<String>>,
}

impl Server for Canned {
    fn post(&self, _path: &str, _body: &str) -> Option<(u16, String)> {
        None
    }

    fn get(&self, path: &str) -> Option<(u16, String)> {
        self.asked.lock().unwrap().push(path.to_owned());

        self.reply.clone()
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();

    assert!(out.status.success(), "{args:?}");

    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A root whose workspace `w` claims PR 7 on branch `b1` of `app` (origin on GitHub); the repo's HEAD.
fn world(claim: &str) -> (tempfile::TempDir, Env, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let app: PathBuf = root.join("w/app");

    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(root.join(".overbridge")).unwrap();
    git(&app, &["init", "-q", "-b", "b1"]);
    git(&app, &["remote", "add", "origin", "git@github.com:o/r.git"]);
    git(&app, &["commit", "-q", "--allow-empty", "-m", "one"]);
    std::fs::write(
        root.join(".overbridge/state.json"),
        format!(r#"{{"version":1,"workspaces":{{"w":{{"repos":{{"app":{claim}}}}}}}}}"#),
    )
    .unwrap();
    let head = git(&app, &["rev-parse", "HEAD"]);
    let env = Env {
        cwd: app,
        root,
        name: Some("w".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    (dir, env, head)
}

fn printed(env: &Env, server: &Canned, args: &[&str]) -> (Exit, String, String) {
    let words: Vec<String> = args.iter().map(|word| (*word).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run_with(
        (env, BOTS),
        &words,
        server,
        (
            ob_provider::registry![],
            CI.runs,
            ob_provider_github_run::FORGE,
            &[],
        ),
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    (
        exit,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn bundle() -> serde_json::Value {
    serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/pr-context-plain.bundle.json"),
        )
        .unwrap(),
    )
    .unwrap()
}

#[test]
fn the_served_bundle_prints_and_the_server_is_asked_by_repo_pr_and_fresh() {
    let (_dir, env, _head) = world(r#"{"branch":"b1","pr":7}"#);
    let reply = serde_json::json!({ "ok": true, "bundle": bundle(), "ageMs": 4400 });
    let server = Canned {
        reply: Some((200, reply.to_string())),
        asked: Mutex::default(),
    };
    let (exit, out, err) = printed(&env, &server, &["pr", "context", "--fresh"]);

    assert_eq!((exit, err.as_str()), (Exit::Code(0), ""));
    assert!(
        out.starts_with("o/r#7 Add the thing\nhttps://github.com/o/r/pull/7\nstate OPEN"),
        "{out}"
    );
    assert!(out.contains("read 4s ago"), "{out}");
    assert_eq!(
        server.asked.lock().unwrap().as_slice(),
        ["/pr-context?repo=o%2Fr&pr=7&fresh=1".to_owned()]
    );
}

#[test]
fn json_prints_one_compact_line_with_the_stale_note() {
    let (_dir, env, _head) = world(r#"{"branch":"b1","pr":7}"#);
    let reply = serde_json::json!({ "ok": true, "bundle": bundle(), "ageMs": 150_000, "stale": true, "note": "rate limit reached" });
    let server = Canned {
        reply: Some((502, reply.to_string())),
        asked: Mutex::default(),
    };
    let (exit, out, _) = printed(&env, &server, &["pr", "context", "app", "--json"]);
    let line: serde_json::Value = serde_json::from_str(out.trim_end()).unwrap();

    assert_eq!(exit, Exit::Code(0));
    assert_eq!(out.matches('\n').count(), 1);
    assert_eq!(
        (
            line["pr"].as_str(),
            line["ageSeconds"].as_u64(),
            line["note"].as_str()
        ),
        (Some("o/r#7"), Some(150), Some("stale: rate limit reached"))
    );
}

#[test]
fn a_served_refusal_exits_one_naming_the_reason() {
    let (_dir, env, _head) = world(r#"{"branch":"b1","pr":7}"#);
    let server = Canned {
        reply: Some((
            502,
            r#"{"ok":false,"reason":"rate limit reached","paused":true}"#.to_owned(),
        )),
        asked: Mutex::default(),
    };

    assert_eq!(
        printed(&env, &server, &["pr", "context"]),
        (
            Exit::Code(1),
            String::new(),
            "no context for o/r#7: rate limit reached\n".to_owned()
        )
    );
}

#[test]
fn a_claim_problem_is_worded_like_the_other_pr_commands() {
    let (_dir, env, _head) = world(r#"{"branch":"b1"}"#);
    let server = Canned {
        reply: None,
        asked: Mutex::default(),
    };

    assert_eq!(
        printed(&env, &server, &["pr", "context", "app"]),
        (
            Exit::Code(1),
            String::new(),
            "overbridge: w/app has no PR recorded. Run overbridge pr app, or pass --pr <number>\n"
                .to_owned()
        )
    );
    assert_eq!(
        printed(&env, &server, &["pr", "context", "app", "--bogus"]),
        (
            Exit::Code(1),
            String::new(),
            "overbridge: Unknown option '--bogus'\n".to_owned()
        )
    );
    assert!(server.asked.lock().unwrap().is_empty());
}
