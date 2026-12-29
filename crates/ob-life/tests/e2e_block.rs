//! `block` against real tmux, git worktrees and a fixture root.
//!
//! The workspace is marked with what it waits on, its handoff written and its tab closed; a block that could
//! never thaw is refused with nothing changed. `--on-pr` reads the PR with a `gh` on the test's `PATH`.

mod common;
mod exe;
mod tmux;

use common::{Ran, Res, World, drive, world};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};
use tmux::{Server, args};

fn session(server: &Server) -> Res<()> {
    let made = server.tmux(&[
        "new-session",
        "-d",
        "-s",
        "ob",
        "-n",
        "@root",
        "-x",
        "200",
        "-y",
        "50",
        "cat",
    ]);

    if made.ok {
        Ok(())
    } else {
        Err(format!("tmux could not start: {}", made.stderr).into())
    }
}

fn run(server: &Server, world: &World, words: &[&str]) -> Res<Ran> {
    run_as(server, world, words, &[])
}

fn run_as(server: &Server, world: &World, words: &[&str], vars: &[(&str, &str)]) -> Res<Ran> {
    drive(world, None, &args(words), &server.client("ob"), vars)
}

fn state(world: &World) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?)
}

fn windows(server: &Server) -> Vec<String> {
    server
        .tmux(&["list-windows", "-t", "ob", "-F", "#{window_name}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Give w1's worktree a remote-tracking ref, so its one commit counts as pushed.
fn pushed(world: &World) -> Res<()> {
    let made = std::process::Command::new("git")
        .args(["-C"])
        .arg(world.root.join("w1/app"))
        .args(["update-ref", "refs/remotes/origin/feat/x", "HEAD"])
        .output()?;

    if made.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&made.stderr).into_owned().into())
    }
}

#[test]
fn a_blocked_workspace_records_what_it_waits_on_and_the_handoff_says_so() -> Res<()> {
    let server = Server::start("block");
    session(&server)?;
    assert!(
        server
            .tmux(&["new-window", "-d", "-t", "ob", "-n", "w2", "cat"])
            .ok
    );
    let world = world("go")?;
    pushed(&world)?;

    let ran = run(&server, &world, &["block", "w2", "--on", "w1"])?;
    let mark = state(&world)?["workspaces"]["w2"]["iceboxed"].clone();
    let handoff = mark["handoff"].as_str().unwrap_or_default().to_owned();
    let text = std::fs::read_to_string(&handoff)?;

    assert_eq!(ran.code, 0);
    assert_eq!(
        ran.out,
        format!("blocked w2 on w1. The handoff is at {handoff}. It thaws when w1 merges")
    );
    assert_eq!(mark["reason"], "blocked");
    assert_eq!(
        mark["blocked"],
        serde_json::json!({"on": {"ws": "w1", "repo": "app", "branch": "feat/x"}})
    );
    assert!(
        text.contains("You are blocked on w1 (app:feat/x). overbridge thaws you when it merges."),
        "{text}"
    );
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_block_that_would_never_thaw_is_refused() -> Res<()> {
    let server = Server::start("block-refused");
    session(&server)?;
    let world = world("go")?;
    pushed(&world)?;
    assert_eq!(
        run(&server, &world, &["block", "w1", "--on", "w3"])?.code,
        0
    );
    let file = world.root.join(".overbridge/state.json");
    let before = std::fs::read_to_string(&file)?;
    let said = |ran: Ran| (ran.code, ran.err);
    let agent = [("CLAUDECODE", "1"), ("OVERBRIDGE_NAME", "w2")];

    let own = run(&server, &world, &["block", "w2", "--on", "w2"])?;
    let cycle = run(&server, &world, &["block", "w3", "--on", "w1"])?;
    let again = run(&server, &world, &["block", "w1", "--on", "w2"])?;
    let other = run_as(&server, &world, &["block", "w3", "--on", "w2"], &agent)?;
    let usage = run(&server, &world, &["block", "w2"])?;

    assert_eq!(
        said(own),
        (1, "overbridge: w2 cannot be blocked on itself".to_owned())
    );
    assert_eq!(
        said(cycle),
        (
            1,
            "overbridge: w1 is itself waiting on w3. A cycle would never thaw".to_owned()
        )
    );
    assert_eq!(
        said(again),
        (1, "overbridge: w1 is already blocked".to_owned())
    );
    assert_eq!(
        said(other),
        (
            1,
            "overbridge: an agent can block only its own workspace".to_owned()
        )
    );
    assert_eq!(
        said(usage),
        (
            1,
            "overbridge: usage: overbridge block <name> --on <workspace> | --on-pr <owner/name#n|PR url>"
                .to_owned()
        )
    );
    assert_eq!(std::fs::read_to_string(&file)?, before);

    Ok(())
}

/// A `gh` that logs its args and answers every read with PR 4 of acme/app as `state`, CI `checks` on head abc123. Returns its folder and the
/// `PATH` with it first.
fn fake_gh(state: &str, checks: &str) -> Res<(tempfile::TempDir, String)> {
    let dir = tempfile::tempdir()?;
    let reply = format!(
        r#"{{"data":{{"repository":{{"i4":{{"__typename":"PullRequest","number":4,"title":"t","state":"{state}","url":"https://github.com/acme/app/pull/4","closedAt":null,"mergedAt":null,"updatedAt":"2026-01-01T00:00:00Z","body":"","isDraft":false,"headRefName":"feat/o","baseRefName":"main","headRefOid":"abc123","mergeable":"MERGEABLE","mergeStateStatus":"CLEAN","reviewDecision":null,"author":{{"login":"a"}},"repository":{{"nameWithOwner":"acme/app"}},"labels":{{"nodes":[]}},"closingIssuesReferences":{{"nodes":[]}},"reviewThreads":{{"nodes":[]}},"commits":{{"nodes":[{{"commit":{{"statusCheckRollup":{{"state":"{checks}"}}}}}}]}}}}}}}}}}"#
    );
    let script = dir.path().join("gh");

    std::fs::write(dir.path().join("reply.json"), reply)?;
    std::fs::write(
        &script,
        "#!/bin/sh\nhere=\"$(dirname \"$0\")\"\nprintf '%s\\n' \"$*\" >> \"$here/gh.log\"\ncat \"$here/reply.json\"\n",
    )?;
    let made = std::process::Command::new("chmod")
        .arg("+x")
        .arg(&script)
        .output()?;

    if !made.status.success() {
        return Err(String::from_utf8_lossy(&made.stderr).into_owned().into());
    }
    let path = format!(
        "{}:{}",
        dir.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );

    Ok((dir, path))
}

#[test]
fn a_pr_block_records_the_pr_and_what_already_fails_on_it_and_closes_the_tab() -> Res<()> {
    let server = Server::start("block-pr");
    session(&server)?;
    assert!(
        server
            .tmux(&["new-window", "-d", "-t", "ob", "-n", "w2", "cat"])
            .ok
    );
    let world = world("go")?;
    pushed(&world)?;
    let (bin, path) = fake_gh("OPEN", "FAILURE")?;

    let ran = run_as(
        &server,
        &world,
        &[
            "block",
            "w2",
            "--on-pr",
            "https://github.com/acme/app/pull/4",
        ],
        &[("PATH", &path)],
    )?;
    let mark = state(&world)?["workspaces"]["w2"]["iceboxed"].clone();
    let handoff = mark["handoff"].as_str().unwrap_or_default().to_owned();
    let text = std::fs::read_to_string(&handoff)?;
    let asked = std::fs::read_to_string(bin.path().join("gh.log"))?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(
        ran.out,
        format!(
            "blocked w2 on https://github.com/acme/app/pull/4. The handoff is at {handoff}. The watch thaws it when that PR merges, its CI fails or it conflicts"
        )
    );
    assert_eq!(mark["reason"], "blocked");
    assert_eq!(
        mark["blocked"],
        json!({"onPr": {"slug": "acme/app", "pr": 4}, "seen": {"ci": "abc123"}})
    );
    assert!(
        text.contains("You are blocked on acme/app#4. overbridge's watch thaws you when it merges, fails CI or conflicts."),
        "{text}"
    );
    assert!(
        asked.starts_with("api graphql -f query=")
            && asked.contains("owner=acme")
            && asked.contains("name=app"),
        "{asked}"
    );
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_pr_block_with_nothing_to_wait_for_is_refused_and_leaves_the_tab_open() -> Res<()> {
    let server = Server::start("block-pr-refused");
    session(&server)?;
    assert!(
        server
            .tmux(&["new-window", "-d", "-t", "ob", "-n", "w2", "cat"])
            .ok
    );
    let world = world("go")?;
    pushed(&world)?;
    let before = state(&world)?;
    let (_merged_bin, merged_path) = fake_gh("MERGED", "SUCCESS")?;
    let (_open_bin, open_path) = fake_gh("OPEN", "SUCCESS")?;
    std::fs::write(world.root.join("config.yml"), "watch:\n  enabled: false\n")?;

    let off = run_as(
        &server,
        &world,
        &["block", "w2", "--on-pr", "acme/app#4"],
        &[("PATH", &open_path)],
    )?;
    std::fs::remove_file(world.root.join("config.yml"))?;
    let merged = run_as(
        &server,
        &world,
        &["block", "w2", "--on-pr", "acme/app#4"],
        &[("PATH", &merged_path)],
    )?;
    let named = run_as(
        &server,
        &world,
        &["block", "w2", "--on-pr", "acme/app"],
        &[("PATH", &open_path)],
    )?;

    assert_eq!(
        (off.code, off.err.as_str()),
        (
            1,
            "overbridge: the watch is off (`watch.enabled` in the root config.yml), so nothing would read the PR or thaw the workspace. Turn it on, or wait on the PR by hand"
        )
    );
    assert_eq!(
        (merged.code, merged.err.as_str()),
        (
            1,
            "overbridge: acme/app#4 is merged, so there is nothing to wait for"
        )
    );
    assert_eq!(
        (named.code, named.err.as_str()),
        (
            1,
            "overbridge: not a PR: 'acme/app'. Pass owner/name#number or a GitHub PR URL"
        )
    );
    assert_eq!(state(&world)?, before);
    assert_eq!(windows(&server), ["@root", "w2"]);

    Ok(())
}

fn tick(server: &Server, world: &World, path: &str) -> Res<()> {
    tick_with(server, world, path, &[])
}

fn tick_with(server: &Server, world: &World, path: &str, vars: &[(&str, &str)]) -> Res<()> {
    let vars = [&[("PATH", path)], vars].concat();
    let ran = run_as(server, world, &["watch", "effect", "blockers"], &vars)?;

    assert_eq!(ran.code, 0, "{}", ran.err);

    Ok(())
}

fn inbox(world: &World, ws: &str) -> Res<String> {
    Ok(std::fs::read_to_string(
        world.root.join(format!(".overbridge/inbox/{ws}.json")),
    )?)
}

#[test]
fn a_wait_iceboxes_and_the_watch_ends_it_with_one_event_and_clears_it() -> Res<()> {
    let server = Server::start("wait-pr");
    session(&server)?;
    assert!(
        server
            .tmux(&["new-window", "-d", "-t", "ob", "-n", "w2", "cat"])
            .ok
    );
    let world = world("go")?;
    pushed(&world)?;
    let (_running_bin, running) = fake_gh("OPEN", "PENDING")?;
    let (_passed_bin, passed) = fake_gh("OPEN", "SUCCESS")?;
    let words = [
        "wait",
        "w2",
        "--until",
        "pr-passes:acme/app#4",
        "--until",
        "after:1d",
        "--icebox",
    ];

    let registered = run_as(&server, &world, &words, &[("PATH", &running)])?;
    let record = state(&world)?["workspaces"]["w2"].clone();

    assert_eq!(registered.code, 0, "{}", registered.err);
    assert_eq!(record["iceboxed"]["reason"], "blocked");
    assert_eq!(record["waits"].as_array().map(Vec::len), Some(2));
    assert_eq!(windows(&server), ["@root"]);

    tick(&server, &world, &running)?;
    assert_eq!(state(&world)?["workspaces"]["w2"]["waits"], record["waits"]);

    tick(&server, &world, &passed)?;
    let events = inbox(&world, "w2")?;

    assert!(
        events.contains("What you waited for happened: CI passed on acme/app#4."),
        "{events}"
    );
    assert_eq!(state(&world)?["workspaces"]["w2"]["waits"], Value::Null);

    Ok(())
}

#[test]
fn a_thaw_from_an_inbox_pause_keeps_the_waits() -> Res<()> {
    let server = Server::start("wait-pause");
    session(&server)?;
    assert!(
        server
            .tmux(&["new-window", "-d", "-t", "ob", "-n", "w2", "cat"])
            .ok
    );
    let world = world("go")?;
    pushed(&world)?;
    let (bin, path) = fake_gh("OPEN", "PENDING")?;
    // The thawed tab runs overbridge itself, which a test sandbox has no `ob` on `PATH` for.
    let own = bin.path().join("ob");
    exe::write(&own, "#!/bin/sh\nexec sleep 60\n")?;
    let own = own.to_string_lossy().into_owned();
    let vars = [
        ("PATH", path.as_str()),
        ("OVERBRIDGE_SELF", own.as_str()),
        ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
    ];
    let run = |words: &[&str]| run_as(&server, &world, words, &vars);

    for words in [
        &["wait", "w2", "--until", "after:1d"][..],
        &["icebox", "w2", "--wait-inbox"],
        &["thaw", "w2"],
    ] {
        let done = run(words)?;

        assert_eq!(done.code, 0, "{}", done.err);
    }

    let record = state(&world)?["workspaces"]["w2"].clone();

    assert_eq!(record["iceboxed"], Value::Null);
    assert_eq!(record["waits"].as_array().map(Vec::len), Some(1));

    Ok(())
}

#[test]
fn a_wait_already_met_or_impossible_is_refused_with_nothing_changed() -> Res<()> {
    let server = Server::start("wait-refused");
    session(&server)?;
    let world = world("go")?;
    pushed(&world)?;
    let before = state(&world)?;
    let (_passed_bin, passed) = fake_gh("OPEN", "SUCCESS")?;
    let (_closed_bin, closed) = fake_gh("CLOSED", "SUCCESS")?;
    let ask = |until: &str, path: &str| {
        run_as(
            &server,
            &world,
            &["wait", "w2", "--until", until],
            &[("PATH", path)],
        )
    };

    let met = ask("pr-passes:acme/app#4", &passed)?;
    let gone = ask("pr-merged:acme/app#4", &closed)?;

    assert_eq!(
        (met.code, met.err.as_str()),
        (
            1,
            "overbridge: nothing to wait for: CI passed on acme/app#4"
        )
    );
    assert_eq!(
        (gone.code, gone.err.as_str()),
        (
            1,
            "overbridge: it can never happen: acme/app#4 was closed without merging"
        )
    );
    assert_eq!(state(&world)?, before);

    Ok(())
}

#[test]
fn a_default_branch_wait_follows_the_watchs_own_read() -> Res<()> {
    let server = Server::start("wait-main");
    session(&server)?;
    let world = world("go")?;
    pushed(&world)?;
    let (_bin, path) = fake_gh("OPEN", "SUCCESS")?;
    let stored = |state: &str| {
        std::fs::write(
            world.root.join(".overbridge/main-ci.json"),
            json!({"at": 9_999_999_999_999_u64, "repos": [{"repo": "tool", "state": state}]})
                .to_string(),
        )
    };
    std::fs::write(
        world.root.join("repos.toml"),
        "[repos.tool]\nurl = \"git@github.com:acme/tool.git\"\n",
    )?;
    stored("failing")?;

    let registered = run_as(
        &server,
        &world,
        &["wait", "w2", "--until", "main-passes:tool"],
        &[("PATH", &path)],
    )?;
    stored("passing")?;
    tick(&server, &world, &path)?;
    let events = inbox(&world, "w2")?;

    assert_eq!(registered.code, 0, "{}", registered.err);
    assert!(
        events.contains("the default branch of tool is passing"),
        "{events}"
    );

    Ok(())
}

#[test]
fn a_repo_not_found_for_a_day_is_told_once_and_the_block_stays() -> Res<()> {
    let server = Server::start("block-unreadable");
    session(&server)?;
    assert!(
        server
            .tmux(&["new-window", "-d", "-t", "ob", "-n", "w2", "cat"])
            .ok
    );
    let world = world("go")?;
    pushed(&world)?;
    let (_open_bin, open) = fake_gh("OPEN", "SUCCESS")?;
    let (lost_bin, lost) = fake_gh("OPEN", "SUCCESS")?;
    std::fs::write(
        lost_bin.path().join("reply.json"),
        r#"{"data":{"repository":null},"errors":[{"type":"NOT_FOUND","path":["repository"],"message":"gone"}]}"#,
    )?;
    let kept = world.root.join(".overbridge/unreadable-repos.json");

    let blocked = run_as(
        &server,
        &world,
        &["block", "w2", "--on-pr", "acme/app#4"],
        &[("PATH", &open)],
    )?;
    let mark = state(&world)?["workspaces"]["w2"]["iceboxed"].clone();
    tick(&server, &world, &lost)?;
    let early = inbox(&world, "w2").unwrap_or_default();
    // as if the first not-found read was long ago
    std::fs::write(&kept, r#"{"acme/app":{"since":1}}"#)?;
    tick(&server, &world, &lost)?;
    tick(&server, &world, &lost)?;
    let events = inbox(&world, "w2")?;

    assert_eq!(blocked.code, 0, "{}", blocked.err);
    assert!(!early.contains("acme/app"), "{early}");
    assert_eq!(
        events.matches("GitHub cannot find acme/app").count(),
        1,
        "{events}"
    );
    assert_eq!(state(&world)?["workspaces"]["w2"]["iceboxed"], mark);

    Ok(())
}

#[test]
fn a_pr_blocker_closed_unmerged_reaches_the_inbox() -> Res<()> {
    let server = Server::start("block-gone");
    session(&server)?;
    assert!(
        server
            .tmux(&["new-window", "-d", "-t", "ob", "-n", "w2", "cat"])
            .ok
    );
    let world = world("go")?;
    pushed(&world)?;
    let (_open_bin, open) = fake_gh("OPEN", "SUCCESS")?;
    let (_closed_bin, closed) = fake_gh("CLOSED", "SUCCESS")?;

    let blocked = run_as(
        &server,
        &world,
        &["block", "w2", "--on-pr", "acme/app#4"],
        &[("PATH", &open)],
    )?;
    tick(&server, &world, &closed)?;
    tick(&server, &world, &closed)?;
    let events = inbox(&world, "w2")?;

    assert_eq!(blocked.code, 0, "{}", blocked.err);
    assert!(
        events.contains("can no longer happen: acme/app#4 was closed without merging"),
        "{events}"
    );

    Ok(())
}

#[test]
fn a_wait_that_can_never_be_met_wakes_today_and_is_marked_from_the_next_release() -> Res<()> {
    for (next, woken) in [("", true), ("1", false)] {
        let server = Server::start(&format!("wait-gone-{next}"));
        session(&server)?;
        assert!(
            server
                .tmux(&["new-window", "-d", "-t", "ob", "-n", "w2", "cat"])
                .ok
        );
        let world = world("go")?;
        pushed(&world)?;
        let (_running_bin, running) = fake_gh("OPEN", "PENDING")?;
        let (_closed_bin, closed) = fake_gh("CLOSED", "SUCCESS")?;
        let words = ["wait", "w2", "--until", "pr-passes:acme/app#4", "--pause"];
        let registered = run_as(&server, &world, &words, &[("PATH", &running)])?;

        assert_eq!(registered.code, 0, "{}", registered.err);

        tick_with(&server, &world, &closed, &[("OVERBRIDGE_NEXT", next)])?;
        let record = state(&world)?["workspaces"]["w2"].clone();

        assert_eq!(inbox(&world, "w2").is_ok(), woken, "{record}");
        assert_eq!(record["stranded"].is_object(), !woken, "{record}");
        assert_eq!(record["waits"].is_array(), !woken, "{record}");
    }

    Ok(())
}
