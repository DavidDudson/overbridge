//! `overbridge prs refresh` and `reviews refresh` over the fixture in `tests/prlist`, with its fake
//! `gh` script: the files in `tests/prlist/expected` are what the commands write and send.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use ob_env::Env;
use ob_refresh::prlist_refresh::{Done, Gh, Held, Kind, run_with};
use ob_refresh::prlist_rows::{
    detail_command, probe_command, review_detail_command, review_search, rows_from_reviews,
    search_command, search_query,
};
use ob_refresh::refresh::Exit;
use pretty_assertions::assert_eq;
use regress::Regex;
use serde_json::{Value, json};

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

const NOW: i64 = 1_800_000_000_000;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/prlist")
}

/// Runs the fixture's `bin/gh` script in place of `gh`, answering as `fake` says.
struct Script {
    fake: String,
    calls: AtomicUsize,
}

impl Script {
    fn new(fake: &str) -> Self {
        Self {
            fake: fake.to_owned(),
            calls: AtomicUsize::new(0),
        }
    }
}

impl Gh for Script {
    fn var(&self, _key: &str) -> Option<String> {
        None
    }

    fn now(&self) -> i64 {
        NOW
    }

    fn run(&self, cmd: &[String], _limit: Duration) -> Option<Done> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let (_, args) = cmd.split_first()?;
        let out = Command::new(fixture().join("bin/gh"))
            .args(args)
            .env("FAKE_GH", &self.fake)
            .output()
            .ok()?;

        Some(Done {
            ok: out.status.success(),
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).trim().to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        })
    }
}

type Fallible<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn copy(from: &Path, to: &Path) -> Fallible {
    std::fs::create_dir_all(to)?;

    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());

        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }

    Ok(())
}

fn root() -> Fallible<(tempfile::TempDir, Env)> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("root");

    copy(&fixture().join("root"), &root)?;

    let env = Env {
        cwd: root.clone(),
        root: root.canonicalize()?,
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    Ok((dir, env))
}

fn replace_all(re: &Regex, text: &str, with: impl Fn(&str) -> String) -> Fallible<String> {
    let mut out = String::new();
    let mut at = 0;

    for module in re.find_iter(text) {
        let key = module.group(1).ok_or("a key group")?;

        out.push_str(text.get(at..key.end).ok_or("text before the key")?);
        out.push_str(&with(text.get(module.range()).ok_or("the match")?));
        at = module.end();
    }
    out.push_str(text.get(at..).ok_or("text after the last match")?);

    Ok(out)
}

/// The clock is the only thing that differs between two runs.
fn unclocked(text: &str) -> Fallible<String> {
    let times = Regex::new(r#"("(?:at|fullAt|realAt)": ?)\d+"#).map_err(|err| err.to_string())?;
    let seen = Regex::new(r#"("seenAt": ?")(?!1999)[^"]*""#).map_err(|err| err.to_string())?;
    let text = replace_all(&times, text, |_| "0".to_owned())?;

    replace_all(&seen, &text, |_| "NOW\"".to_owned())
}

/// `gh` with the environment variables `vars` and the fixed clock.
struct Fixed<'a> {
    gh: &'a dyn Gh,
    vars: &'a [(&'a str, &'a str)],
}

impl Gh for Fixed<'_> {
    fn run(&self, cmd: &[String], limit: Duration) -> Option<Done> {
        self.gh.run(cmd, limit)
    }

    fn var(&self, key: &str) -> Option<String> {
        self.vars
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| (*value).to_owned())
    }

    fn now(&self) -> i64 {
        NOW
    }
}

fn run(
    env: &Env,
    gh: &dyn Gh,
    vars: &[(&str, &str)],
    kind: Kind,
    args: &[&str],
) -> (Exit, Vec<String>) {
    let name = match kind {
        Kind::Prs => "prlist-prs.json",
        Kind::Reviews => "prlist-reviews.json",
    };
    let path = env.meta().join(name);
    let save = |cache: &Value| {
        let text = serde_json::to_string_pretty(cache).map_err(|err| err.to_string())?;

        std::fs::write(&path, format!("{text}\n")).map_err(|err| err.to_string())
    };
    let held = Held {
        old: std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok()),
        save: &save,
    };
    let (exit, line) = run_with(env, (BOTS, &Fixed { gh, vars }), kind, args, held);

    (exit, line.into_iter().collect())
}

fn expected(name: &str) -> Fallible<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        fixture().join("expected").join(name),
    )?)?)
}

#[test]
fn the_caches_the_notification_state_and_the_logs_are_what_typescript_writes() {
    let (dir, env) = root().unwrap();
    let config = dir.path().join("gh");
    let vars = [("GH_CONFIG_DIR", config.to_str().unwrap())];
    let mut got = Vec::new();

    for step in expected("steps.json").unwrap().as_array().unwrap() {
        let args: Vec<&str> = step["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|arg| arg.as_str().unwrap())
            .collect();
        let kind = if args[0] == "prs" {
            Kind::Prs
        } else {
            Kind::Reviews
        };
        let gh = Script::new(step["fake"].as_str().unwrap());
        let (exit, log) = run(&env, &gh, &vars, kind, &args[2..]);
        let files: serde_json::Map<String, Value> = step["files"]
            .as_object()
            .unwrap()
            .keys()
            .map(|file| {
                let text = std::fs::read_to_string(env.meta().join(file)).ok();

                (
                    file.clone(),
                    text.map_or(Value::Null, |item| Value::String(unclocked(&item).unwrap())),
                )
            })
            .collect();

        assert_eq!(exit, Exit::Code(0), "{}", step["name"]);
        got.push(json!({
            "name": step["name"],
            "args": step["args"],
            "fake": step["fake"],
            "exit": 0,
            "stdout": "",
            "stderr": if log.is_empty() { String::new() } else { format!("{}\n", log.join("\n")) },
            "files": files,
        }));
    }

    assert_eq!(Value::Array(got), expected("steps.json").unwrap());
}

#[test]
fn the_commands_are_the_ones_typescript_sends() {
    let org = |names: &[&str]| {
        names
            .iter()
            .map(|count| (*count).to_owned())
            .collect::<Vec<_>>()
    };
    let got = json!({
        "search": search_command(&org(&["Acme", "b"]), 7, NOW).unwrap(),
        "searchNoOrgs": search_command(&[], 100, NOW).unwrap(),
        "searchQuery": search_query(&org(&["Acme"])),
        "details": detail_command(&org(&["I1", "I2"])),
        "probe": probe_command("is:pr x"),
        "reviewDetail": review_detail_command(&org(&["I1", "I2"])),
        "reviewSearch": review_search("me", Some("Acme")),
    });

    assert_eq!(got, expected("commands.json").unwrap());
}

#[test]
fn what_it_cannot_reproduce_fails_with_nothing_written() {
    let (dir, env) = root().unwrap();
    let config = dir.path().join("gh");
    let vars = [("GH_CONFIG_DIR", config.to_str().unwrap())];
    let gh = Script::new("");
    let before = std::fs::read_to_string(env.meta().join("prlist-prs.json")).unwrap();

    assert_eq!(
        run(&env, &gh, &vars, Kind::Prs, &["--other"]),
        (
            Exit::Code(1),
            vec![
                "overbridge: usage: overbridge prs [refresh [--force]|triage [--json] [--cached]]"
                    .to_owned()
            ]
        )
    );
    assert_eq!(
        run(&env, &gh, &vars, Kind::Prs, &["now"]),
        (
            Exit::Code(1),
            vec![
                "overbridge: usage: overbridge prs [refresh [--force]|triage [--json] [--cached]]"
                    .to_owned()
            ]
        )
    );
    assert_eq!(
        gh.calls.load(Ordering::SeqCst),
        0,
        "no call before a failure"
    );
    assert_eq!(
        std::fs::read_to_string(env.meta().join("prlist-prs.json")).unwrap(),
        before
    );
    assert_eq!(env.meta().join("prlist-reviews.json").exists(), false);
    assert_eq!(env.meta().join("values.json").exists(), false);
}

#[test]
fn a_gh_token_names_the_account_by_bun_hash_in_the_values_key() {
    let (_dir, env) = root().unwrap();
    let gh = Script::new("");
    let (exit, log) = run(&env, &gh, &[("GH_TOKEN", "t")], Kind::Reviews, &[]);
    let values = std::fs::read_to_string(env.meta().join("values.json")).unwrap();

    assert_eq!(
        (exit, log),
        (Exit::Code(0), vec!["reviews: 3 open PR(s)".to_owned()])
    );
    assert!(
        values.contains("\"gh:user:token-gxllnxuy7hbh\""),
        "{values}"
    );
}

/// Answers the notifications call as `feed` says and every other call from the fixture, keeping the commands it was given.
struct Spy {
    feed: String,
    inner: Script,
    seen: std::sync::Mutex<Vec<String>>,
}

impl Spy {
    fn new(feed: &str) -> Self {
        Self {
            feed: feed.to_owned(),
            inner: Script::new(""),
            seen: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn notifications(&self) -> usize {
        self.seen.lock().map_or(0, |seen| {
            seen.iter()
                .filter(|ch| ch.contains("notifications"))
                .count()
        })
    }
}

impl Gh for Spy {
    fn var(&self, key: &str) -> Option<String> {
        self.inner.var(key)
    }

    fn now(&self) -> i64 {
        NOW
    }

    fn run(&self, cmd: &[String], limit: Duration) -> Option<Done> {
        if let Ok(mut seen) = self.seen.lock() {
            seen.push(cmd.join(" "));
        }

        if cmd.iter().any(|first| first.starts_with("notifications")) {
            return Some(Done {
                ok: true,
                code: Some(0),
                stdout: self.feed.clone(),
                stderr: String::new(),
            });
        }

        self.inner.run(cmd, limit)
    }
}

const URL: &str = "https://github.com/Acme/app/pull/1";

/// A young cache of one open PR, a quiet-able notification state and `extra` after the config's `github-orgs`.
fn young(extra: &str) -> Fallible<(tempfile::TempDir, Env, String)> {
    let (dir, env) = root()?;
    let cache = json!({
        "at": NOW - 1000,
        "rows": [{"url": URL, "repo": "Acme/app", "number": 1, "ci": "pending", "pending": ["Deploy prod"]}],
        "signature": "s",
        "fullAt": NOW - 1000
    });
    let path = env.meta().join("prlist-prs.json");
    let text = format!("{}\n", serde_json::to_string_pretty(&cache)?);

    std::fs::write(
        env.root.join("config.yml"),
        format!("version: 1\ngithub-orgs: [Acme]\n{extra}"),
    )?;
    std::fs::write(&path, &text)?;
    std::fs::write(
        env.meta().join("notif-probe.json"),
        format!(
            "{{\"nextAt\":0,\"retryAt\":0,\"realAt\":{},\"seen\":{{}}}}\n",
            NOW - 1000
        ),
    )?;

    Ok((dir, env, text))
}

#[test]
fn a_quiet_feed_keeps_the_young_cache_and_notes_the_next_poll() {
    let (_dir, env, _) = young("").unwrap();
    let gh = Spy::new("HTTP/2.0 304 Not Modified\netag: \"e1\"\nx-poll-interval: 90\n");
    let (exit, log) = run(&env, &gh, &[], Kind::Prs, &[]);
    let cache: Value =
        serde_json::from_str(&std::fs::read_to_string(env.meta().join("prlist-prs.json")).unwrap())
            .unwrap();
    let state = std::fs::read_to_string(env.meta().join("notif-probe.json")).unwrap();

    assert_eq!(
        (exit, log),
        (Exit::Code(0), vec!["prs: 1 open PR(s)".to_owned()])
    );
    assert_eq!(
        gh.seen.lock().unwrap().len(),
        1,
        "the feed alone, no search"
    );
    assert_eq!(cache["at"], json!(NOW));
    assert_eq!(
        state,
        format!(
            "{{\"nextAt\":{},\"retryAt\":0,\"realAt\":{},\"seen\":{{}}}}\n",
            NOW + 90_000,
            NOW - 1000
        )
    );
}

#[test]
fn a_feed_that_names_a_listed_pr_fails_while_a_server_runs() {
    let (_dir, env, text) = young("").unwrap();
    let body = "HTTP/2.0 200 OK\netag: \"e2\"\n\n[{\"updated_at\":\"2026-01-01T00:00:00Z\",\"subject\":{\"url\":\"https://api.github.com/repos/Acme/app/pulls/1\"},\"repository\":{\"full_name\":\"Acme/app\"}}]";
    let gh = Spy::new(body);

    assert_eq!(
        run(&env, &gh, &[], Kind::Prs, &[]),
        (Exit::Code(1), vec!["prs: refresh stopped: a config, cache or reply has an unreadable shape. Nothing was written".to_owned()])
    );
    assert_eq!(
        std::fs::read_to_string(env.meta().join("prlist-prs.json")).unwrap(),
        text
    );
    assert_eq!(gh.notifications(), 1);
}

#[test]
fn a_feed_that_is_no_clear_answer_fails() {
    let (_dir, env, text) = young("").unwrap();
    let gh = Spy::new("not http");

    assert_eq!(
        run(&env, &gh, &[], Kind::Prs, &[]),
        (Exit::Code(1), vec!["prs: refresh stopped: a config, cache or reply has an unreadable shape. Nothing was written".to_owned()])
    );
    assert_eq!(
        std::fs::read_to_string(env.meta().join("prlist-prs.json")).unwrap(),
        text
    );
}

#[test]
fn a_webhook_hint_skips_the_feed_and_reads_in_full() {
    let (_dir, env, _) = young("watch:\n  webhooks:\n    enabled: true\n").unwrap();
    let hint = format!(
        "{{\"repo\":\"Acme/app\",\"at\":{},\"numbers\":[1]}}\n",
        NOW - 5000
    );

    std::fs::write(env.meta().join("watch-hints.jsonl"), hint).unwrap();

    let gh = Spy::new("HTTP/2.0 304 Not Modified\n");
    let (exit, _) = run(&env, &gh, &[], Kind::Prs, &[]);

    assert_eq!(exit, Exit::Code(0));
    assert_eq!(gh.notifications(), 0);
    assert!(gh.seen.lock().unwrap().len() > 1, "the lists were read");
    assert!(!env.meta().join("watch-hints.jsonl").exists());
    assert!(!env.meta().join("watch-hints.jsonl.taken").exists());
}

#[test]
fn ci_gates_pass_a_row_whose_pending_checks_are_all_gates() {
    let (_dir, env, _) = young("defaults:\n  ci:\n    gates: ['^deploy']\n").unwrap();
    let gh = Spy::new("HTTP/2.0 304 Not Modified\n");
    let (exit, _) = run(&env, &gh, &[], Kind::Prs, &[]);
    let cache: Value =
        serde_json::from_str(&std::fs::read_to_string(env.meta().join("prlist-prs.json")).unwrap())
            .unwrap();

    assert_eq!(exit, Exit::Code(0));
    assert_eq!(cache["rows"][0]["ci"], json!("success"));
    assert_eq!(cache["rows"][0]["gated"], json!(true));
}

struct Linking(Script);

impl Gh for Linking {
    fn var(&self, key: &str) -> Option<String> {
        self.0.var(key)
    }

    fn now(&self) -> i64 {
        NOW
    }

    fn run(&self, cmd: &[String], limit: Duration) -> Option<Done> {
        let line = cmd.join(" ");
        let pr = json!({
            "number": 3, "url": "w", "state": "OPEN", "body": "Refs acme/api#2",
            "repository": { "nameWithOwner": "acme/web" },
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "FAILURE" } } }] }
        });
        let reply = if line.contains("review-requested:") {
            json!({ "data": { "search": { "nodes": [{
                "id": "PR_1", "url": "a", "updatedAt": "2026-01-01T00:00:00Z"
            }] } } })
        } else if line.contains("ids[]=PR_1") {
            json!({ "data": { "nodes": [{
                "number": 1, "title": "t", "url": "a", "updatedAt": "2026-01-01T00:00:00Z",
                "isDraft": false, "body": "Closes #2", "repository": { "nameWithOwner": "acme/api" }
            }] } })
        } else if line.contains("timelineItems") {
            json!({ "data": { "i0": { "issueOrPullRequest": {
                "timelineItems": { "nodes": [{ "source": pr }] }
            } } } })
        } else if line.contains(" d0: ") {
            json!({ "data": { "d0": { "issueOrPullRequest": pr } } })
        } else {
            return self.0.run(cmd, limit);
        };

        Some(Done {
            ok: true,
            code: Some(0),
            stdout: reply.to_string(),
            stderr: String::new(),
        })
    }
}

#[test]
fn a_refreshed_review_row_carries_the_prs_of_its_item_with_their_ci() -> Fallible {
    let (_dir, env) = root()?;
    let gh = Linking(Script::new(""));

    let (exit, _) = run(&env, &gh, &[("GH_TOKEN", "t")], Kind::Reviews, &[]);
    let cache: Value = serde_json::from_str(&std::fs::read_to_string(
        env.meta().join("prlist-reviews.json"),
    )?)?;

    assert_eq!(exit, Exit::Code(0));
    assert_eq!(cache["rows"][0]["linked"][0]["repo"], json!("acme/web"));
    assert_eq!(cache["rows"][0]["linked"][0]["ci"], json!("failure"));
    Ok(())
}

/// Three review requests; the probe's update time of #12 is `moved`, and each detail read's ids are kept.
struct Moving {
    script: Script,
    moved: &'static str,
    read: std::sync::Mutex<Vec<String>>,
}

impl Gh for Moving {
    fn var(&self, key: &str) -> Option<String> {
        self.script.var(key)
    }

    fn now(&self) -> i64 {
        NOW
    }

    fn run(&self, cmd: &[String], limit: Duration) -> Option<Done> {
        let ids: Vec<&str> = cmd
            .iter()
            .filter_map(|arg| arg.strip_prefix("ids[]="))
            .collect();

        let mut done = self.script.run(cmd, limit)?;

        if !ids.is_empty() {
            self.read.lock().ok()?.push(ids.join(","));
            let mut reply: Value = serde_json::from_str(&done.stdout).ok()?;

            reply
                .pointer_mut("/data/nodes")?
                .as_array_mut()?
                .retain(|node| ids.contains(&format!("PR_{}", node["number"]).as_str()));
            done.stdout = reply.to_string();
        }

        if cmd.iter().any(|arg| arg.contains("review-requested:")) {
            done.stdout = done.stdout.replace("2026-01-04T00:00:00Z", self.moved);
        }

        Some(done)
    }
}

#[test]
fn a_second_refresh_reads_only_the_review_prs_that_moved() -> Fallible {
    let (_dir, env) = root()?;
    let gh = |moved| Moving {
        script: Script::new(""),
        moved,
        read: std::sync::Mutex::default(),
    };
    let vars = [("GH_TOKEN", "t")];
    let first = gh("2026-01-04T00:00:00Z");
    let second = gh("2026-01-05T00:00:00Z");

    run(&env, &first, &vars, Kind::Reviews, &[]);
    let (exit, _) = run(&env, &second, &vars, Kind::Reviews, &[]);
    let cache: Value = serde_json::from_str(&std::fs::read_to_string(
        env.meta().join("prlist-reviews.json"),
    )?)?;

    assert_eq!(exit, Exit::Code(0));
    assert_eq!(
        *first.read.lock().map_err(|why| why.to_string())?,
        ["PR_11,PR_12,PR_13"]
    );
    assert_eq!(
        *second.read.lock().map_err(|why| why.to_string())?,
        ["PR_12"]
    );
    assert_eq!(cache["rows"].as_array().map(Vec::len), Some(3));
    Ok(())
}

#[test]
fn a_cli_review_row_carries_the_items_and_dependencies_its_body_names() -> Fallible {
    let reply = json!({ "data": { "nodes": [{
        "number": 2, "title": "t", "url": "u", "updatedAt": "2026-01-01T00:00:00Z", "isDraft": false,
        "repository": { "nameWithOwner": "acme/web" },
        "body": "Closes #1\nDepends on acme/api#7"
    }] } });

    let rows =
        rows_from_reviews(BOTS, &reply.to_string(), "me").map_err(|err| format!("{err:?}"))?;
    let row = rows.first().ok_or("a row")?;

    assert_eq!(row["items"], json!(["acme/web#1"]));
    assert_eq!(row["after"], json!(["acme/api#7"]));
    Ok(())
}

#[test]
fn a_list_the_server_does_not_take_fails_the_refresh() {
    let (dir, env) = root().unwrap();
    let config = dir.path().join("gh");
    let vars = [("GH_CONFIG_DIR", config.to_str().unwrap())];
    let gh = Script::new("");
    let save = |_: &Value| Err("no server".to_owned());
    let held = Held {
        old: None,
        save: &save,
    };
    let got = run_with(
        &env,
        (
            BOTS,
            &Fixed {
                gh: &gh,
                vars: &vars,
            },
        ),
        Kind::Reviews,
        &[],
        held,
    );

    assert_eq!(
        got,
        (
            Exit::Code(1),
            Some("reviews: not saved: no server".to_owned())
        )
    );
}
