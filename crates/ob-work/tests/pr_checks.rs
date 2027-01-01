//! `overbridge pr checks` end to end.
//!
//! A workspace claims PR 7 on a real worktree, a fake server replays golden answers, and the golden rows are
//! `tests/golden/pr-checks-*.txt`, also replayed in the unit tests.

use ob_provider_github_actions_run::CI;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};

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
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(path.to_owned());

        self.reply.clone()
    }
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn git(dir: &Path, args: &[&str]) -> Res<String> {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(dir)
        .output()?;

    if !out.status.success() {
        return Err(format!("{args:?}").into());
    }

    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

/// A root whose workspace `w` claims PR 7 on branch `b1` of `app` (origin on GitHub); the repo's HEAD.
fn world(claim: &str) -> Res<(tempfile::TempDir, Env, String)> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let app: PathBuf = root.join("w/app");

    std::fs::create_dir_all(&app)?;
    std::fs::create_dir_all(root.join(".overbridge"))?;
    git(&app, &["init", "-q", "-b", "b1"])?;
    git(&app, &["remote", "add", "origin", "git@github.com:o/r.git"])?;
    git(&app, &["commit", "-q", "--allow-empty", "-m", "one"])?;
    std::fs::write(
        root.join(".overbridge/state.json"),
        format!(r#"{{"version":1,"workspaces":{{"w":{{"repos":{{"app":{claim}}}}}}}}}"#),
    )?;
    let head = git(&app, &["rev-parse", "HEAD"])?;
    let env = Env {
        cwd: app,
        root,
        name: Some("w".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    Ok((dir, env, head))
}

fn printed(env: &Env, server: &Canned, args: &[&str]) -> Res<(Exit, String, String)> {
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

    Ok((exit, String::from_utf8(out)?, String::from_utf8(err)?))
}

#[test]
fn the_claimed_pr_prints_the_rows_and_asks_the_server_for_its_head() -> Res<()> {
    let (_dir, env, head) = world(r#"{"branch":"b1","pr":7}"#)?;
    let reply = serde_json::json!({ "view": {
        "url": "https://github.com/o/r/pull/7", "headRefOid": head,
        "statusCheckRollup": [{ "name": "build", "status": "COMPLETED", "conclusion": "SUCCESS", "detailsUrl": "https://ci/build" }],
    } });
    let server = Canned {
        reply: Some((200, reply.to_string())),
        asked: Mutex::default(),
    };

    assert_eq!(
        printed(&env, &server, &["pr", "checks"])?,
        (
            Exit::Code(0),
            "[{\"name\":\"build\",\"state\":\"SUCCESS\",\"bucket\":\"pass\",\"link\":\"https://ci/build\"}]\n".to_owned(),
            String::new()
        )
    );
    assert_eq!(
        server
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_slice(),
        [format!("/pr-checks?repo=o%2Fr&pr=7&head={head}")]
    );

    Ok(())
}

#[test]
fn a_stale_head_waits_and_says_why() -> Res<()> {
    let (_dir, env, head) = world(r#"{"branch":"b1","pr":7}"#)?;
    let body = serde_json::json!({ "view": {
        "url": "https://github.com/o/r/pull/7", "headRefOid": "b".repeat(40), "statusCheckRollup": [],
    } });
    let server = Canned {
        reply: Some((200, body.to_string())),
        asked: Mutex::default(),
    };
    let (exit, out, err) = printed(&env, &server, &["pr", "checks", "app"])?;

    assert_eq!(exit, Exit::Code(0));
    assert!(
        err.contains(&format!(
            "is not local HEAD {}",
            head.get(..7).ok_or("short head")?
        )),
        "{err}"
    );
    assert_eq!(
        out,
        format!(
            "[{{\"name\":\"GitHub's head bbbbbbb is not local HEAD {short}. Push it, or wait for the next read\",\"state\":\"PENDING\",\"bucket\":\"pending\",\"link\":\"https://github.com/o/r/pull/7\"}}]\n",
            short = head.get(..7).ok_or("short head")?
        )
    );

    Ok(())
}

#[test]
fn a_claim_problem_is_worded_like_typescript() -> Res<()> {
    let (_dir, env, _head) = world(r#"{"branch":"b1"}"#)?;
    let server = Canned {
        reply: None,
        asked: Mutex::default(),
    };

    for (args, want) in [
        (
            vec!["pr", "checks"],
            "overbridge: w has 0 candidate repos. Name one: overbridge pr checks <repo>\n",
        ),
        (
            vec!["pr", "checks", "other"],
            "overbridge: other is not in w\n",
        ),
        (
            vec!["pr", "checks", "app"],
            "overbridge: w/app has no PR recorded. Run overbridge pr app, or pass --pr <number>\n",
        ),
        (
            vec!["pr", "checks", "app", "--pr", "x"],
            "overbridge: --pr takes a PR number, not 'x'\n",
        ),
    ] {
        assert_eq!(
            printed(&env, &server, &args)?,
            (Exit::Code(1), String::new(), want.to_owned()),
            "{args:?}"
        );
    }
    assert!(
        server
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    );

    Ok(())
}
