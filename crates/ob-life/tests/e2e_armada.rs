//! `armada` through `create`, `tick` and `status`, over a fixture root and fake `gh`. The child `start` is a
//! stand-in that logs its call and records the claim.

mod common;
mod exe;
mod fake_obd;

use common::{Opts, Ran, Res, World, drive, drive_with as drive_opts, world};
use fake_obd::FakeObd;
use ob_automation::{AutomationSection, Log, Outcome, Query};
use pretty_assertions::assert_eq;
use std::process::Command;

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// A server that runs the agents of the workspaces these tests make.
fn server() -> std::io::Result<FakeObd> {
    FakeObd::serving(&[
        "/agent/ensure/w1",
        "/agent/ensure/w-5",
        "/agent/ensure/w-6",
        "/session/workspace/w1/reap",
        "/session/workspace/w-5/reap",
        "/session/workspace/w-6/reap",
    ])
}

fn run(world: &World, server: &FakeObd, words: &[&str]) -> Res<Ran> {
    run_as(world, server, None, words)
}

fn run_as(world: &World, server: &FakeObd, bound: Option<&str>, words: &[&str]) -> Res<Ran> {
    drive_with(world, bound, Some(&server.api), words)
}

fn drive_with(
    world: &World,
    bound: Option<&str>,
    obd: Option<&ob_life::SocketApi>,
    words: &[&str],
) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let own = format!("{root}/fake-ob");
    let path = format!("{root}/bin:{}", std::env::var("PATH").unwrap_or_default());
    let mut all = vec!["armada"];
    all.extend_from_slice(words);

    drive_opts(
        world,
        bound,
        &args(&all),
        Opts {
            extra: &[("OVERBRIDGE_SELF", own.as_str()), ("PATH", path.as_str())],
            obd,
            ..Opts::default()
        },
    )
}

/// What `start` was asked, one call a line.
fn started(world: &World) -> String {
    std::fs::read_to_string(world.root.join("starts.log")).unwrap_or_default()
}

/// Make `gh` answer the armada's one read with `repository`.
fn github(world: &World, repository: &str) -> Res<()> {
    let reply = world.root.join("reply.json");

    std::fs::write(
        &reply,
        format!(r#"{{"data":{{"repository":{repository}}}}}"#),
    )?;
    exe::write(
        &world.root.join("bin/gh"),
        format!(
            "#!/bin/sh\nwhile IFS= read -r line || [ -n \"$line\" ]; do printf '%s\\n' \"$line\"; done <'{}'\n",
            reply.display()
        ),
    )?;

    Ok(())
}

fn fixture() -> Res<World> {
    let world = world("start")?;
    let root = world.root.to_string_lossy().into_owned();

    std::fs::write(
        world.root.join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:o/r.git\"\n",
    )?;
    exe::write(
        &world.root.join("fake-ob"),
        format!(
            r#"#!/bin/sh
echo "$2 $3${{7:+ on $7}}" >> '{root}/starts.log'
ws="w-$3"
[ -e '{root}/as-w1' ] && [ "$3" = 5 ] && ws=w1
jq --arg ws "$ws" --arg branch "$3-work" '.workspaces[$ws] = {{repos: {{app: {{branch: $branch}}}}}}' \
  '{root}/.overbridge/state.json' > '{root}/.overbridge/state.tmp'
mv '{root}/.overbridge/state.tmp' '{root}/.overbridge/state.json'
echo "$ws"
"#
        ),
    )?;
    github(&world, "{}")?;
    std::fs::write(
        world.root.join("list.json"),
        r#"{"repo":"app","items":[{"id":5},{"id":6,"after":[5]}]}"#,
    )?;

    Ok(world)
}

#[test]
fn a_dependent_starts_only_once_its_blocker_merged() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();

    let made = run(&world, &server, &["create", "epic", "--file", &list])?;
    assert_eq!(
        (made.code, made.out.contains("epic")),
        (0, true),
        "{}",
        made.err
    );

    for _ in 0..2 {
        let ran = run(&world, &server, &["tick", "epic"])?;
        assert_eq!(ran.code, 0, "{}", ran.err);
    }
    assert_eq!(started(&world), "app 5\n");

    github(
        &world,
        r#"{"h0":{"nodes":[{"number":9,"state":"MERGED","baseRefName":"main","mergeCommit":{"oid":"m9"},"headRefOid":"abc","isCrossRepository":false}]}}"#,
    )?;
    let ran = run(&world, &server, &["tick", "epic"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(started(&world), "app 5\napp 6\n");

    Ok(())
}

#[test]
fn a_tick_closes_an_armada_whose_items_all_landed_and_keeps_its_record() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &list])?;
    run(&world, &server, &["tick", "epic"])?;
    github(
        &world,
        r#"{"h0":{"nodes":[{"number":9,"state":"MERGED","baseRefName":"main","mergeCommit":{"oid":"m9"},"headRefOid":"abc","isCrossRepository":false}]},"i6":{"__typename":"Issue","state":"CLOSED","stateReason":"COMPLETED"}}"#,
    )?;
    for _ in 0..3 {
        let ran = run(&world, &server, &["tick"])?;
        assert_eq!(ran.code, 0, "{}", ran.err);
    }

    let live = run(&world, &server, &["ls"])?;
    assert_eq!(live.out, "");
    let closed = run(&world, &server, &["ls", "--closed"])?;
    assert!(
        closed.out.contains("epic  merge  2/2 landed"),
        "{}",
        closed.out
    );
    let status = run(&world, &server, &["status", "epic"])?;
    assert!(
        status.out.contains("epic (merge mode, closed)"),
        "{}",
        status.out
    );
    assert!(status.out.contains("app#5  merged"), "{}", status.out);
    let inbox = std::fs::read_to_string(world.root.join(".overbridge/inbox/@root.json"))?;
    assert_eq!(inbox.matches("Armada epic is closed").count(), 1, "{inbox}");
    let again = run(&world, &server, &["create", "next", "--file", &list])?;
    assert_eq!(again.code, 0, "{}", again.err);

    Ok(())
}

#[test]
fn creating_over_a_finished_armada_no_pass_closed_keeps_its_record() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &list])?;
    run(&world, &server, &["tick", "epic"])?;
    github(
        &world,
        r#"{"h0":{"nodes":[{"number":9,"state":"MERGED","baseRefName":"main","mergeCommit":{"oid":"m9"},"headRefOid":"abc","isCrossRepository":false}]},"i6":{"__typename":"Issue","state":"CLOSED","stateReason":"COMPLETED"}}"#,
    )?;
    run(&world, &server, &["tick", "epic"])?;

    let again = run(&world, &server, &["create", "epic", "--file", &list])?;

    assert_eq!(again.code, 0, "{}", again.err);
    let closed = run(&world, &server, &["ls", "--closed"])?;
    assert!(
        closed.out.contains("epic  merge  2/2 landed"),
        "{}",
        closed.out
    );

    Ok(())
}

#[test]
fn a_tick_with_no_session_starts_nothing_and_says_why() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &list])?;

    drive_with(&world, None, None, &["tick", "epic"])?;

    assert_eq!(started(&world), "");
    let status = run(&world, &server, &["status", "epic"])?;
    assert!(status.out.contains("app#5  pending"), "{}", status.out);
    assert!(
        status.out.contains("no server to start its agent on"),
        "{}",
        status.out
    );

    Ok(())
}

#[test]
fn a_tick_leaves_the_server_to_the_items_own_start() -> Res<()> {
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server()?, &["create", "epic", "--file", &list])?;
    let obd = FakeObd::serving(&[])?;

    let ran = run(&world, &obd, &["tick", "epic"])?;

    assert_eq!(started(&world), "app 5\n", "{} {}", ran.out, ran.err);
    // the item's own `start` asks the server, never the tick
    assert_eq!(obd.typed(), Vec::<(String, String)>::new());

    Ok(())
}

#[test]
fn a_focus_holds_other_items_until_cleared() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    std::fs::write(
        world.root.join("list.json"),
        r#"{"repo":"app","items":[{"id":5},{"id":6}]}"#,
    )?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();

    run(
        &world,
        &server,
        &["create", "epic", "--file", &list, "--focus", "6"],
    )?;
    run(&world, &server, &["tick", "epic"])?;
    assert_eq!(started(&world), "app 6\n");

    let status = run(&world, &server, &["status", "epic"])?;
    assert!(
        status.out.contains("focus app#6 (chain: app#6)"),
        "{}",
        status.out
    );

    run(&world, &server, &["focus", "epic"])?;
    let status = run(&world, &server, &["status", "epic"])?;
    assert!(!status.out.contains("focus"), "{}", status.out);

    Ok(())
}

#[test]
fn an_armada_priority_is_set_at_create_and_changed_later() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    let listed = || run(&world, &server, &["ls"]).map(|ran| ran.out);

    run(
        &world,
        &server,
        &["create", "epic", "--file", &list, "--priority", "1"],
    )?;
    assert!(listed()?.contains("priority 1"));

    run(&world, &server, &["priority", "epic", "10"])?;
    assert!(listed()?.contains("priority 10"));

    let bad = run(&world, &server, &["priority", "epic", "0"])?;
    assert_eq!(
        (bad.code, listed()?.contains("priority 10")),
        (1, true),
        "{}",
        bad.err
    );

    Ok(())
}

#[test]
fn a_focus_whose_agent_asks_is_reported_stuck() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    std::fs::write(world.root.join("as-w1"), "")?;
    std::fs::write(
        world.root.join("list.json"),
        r#"{"repo":"app","items":[{"id":5},{"id":6}]}"#,
    )?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(
        &world,
        &server,
        &["create", "epic", "--file", &list, "--focus", "5"],
    )?;
    run(&world, &server, &["tick", "epic"])?;
    std::fs::create_dir_all(world.root.join(".overbridge/agent"))?;
    std::fs::write(
        world.root.join(".overbridge/agent/w1.json"),
        r#"{"state":"waiting"}"#,
    )?;

    run(&world, &server, &["tick", "epic"])?;

    let status = run(&world, &server, &["status", "epic"])?;
    assert!(
        status.out.contains("focus stuck (app#5 waiting)"),
        "{}",
        status.out
    );

    Ok(())
}

#[test]
fn a_blocked_workspace_is_frozen_until_its_blocker_merges() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    std::fs::write(world.root.join("as-w1"), "")?;
    std::fs::write(
        world.root.join("list.json"),
        r#"{"repo":"app","items":[{"id":5},{"id":6}]}"#,
    )?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &list])?;
    run(&world, &server, &["tick", "epic"])?;

    let blocked = drive_with(
        &world,
        Some("w1"),
        None,
        &["blocked", "--on", "6", "--why", "needs the schema"],
    )?;
    assert_eq!(blocked.code, 0, "{}", blocked.err);
    let state = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;
    assert!(state.contains(r#""armada": "epic""#), "{state}");
    assert!(state.contains(r#""onItem": "app#6""#), "{state}");
    assert!(
        state.contains(r#""onUrl": "https://github.com/"#),
        "{state}"
    );

    github(
        &world,
        r#"{"i6":{"__typename":"Issue","state":"CLOSED","stateReason":"COMPLETED"}}"#,
    )?;
    let ran = run(&world, &server, &["tick", "epic"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    let log = Log::new(
        &world.root.join(".overbridge"),
        AutomationSection::default(),
    );
    let actions: Vec<String> = log
        .page(&Query::default())
        .entries
        .into_iter()
        .filter(|entry| entry.trigger == "armada" && entry.outcome == Outcome::Done)
        .map(|entry| entry.action)
        .collect();
    for action in ["freeze", "message", "thaw"] {
        assert!(actions.iter().any(|found| found == action), "{actions:?}");
    }
    // the message in its inbox is what thaws it
    let inbox = Command::new("grep")
        .args(["-rl", "next-stack"])
        .arg(world.root.join(".overbridge"))
        .output()?;
    assert!(inbox.status.success(), "{}", ran.out);

    Ok(())
}

fn git(dir: &std::path::Path, words: &[&str]) -> Res<()> {
    let ran = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(words)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()?;

    if ran.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&ran.stderr).into_owned().into())
    }
}

#[test]
fn pr_mode_stacks_on_an_open_blocker_then_retargets_once_it_merges() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let source = world.root.with_file_name("root.src");
    std::fs::write(
        source.join("overbridge.yml"),
        "project-management:\n  name: github\n  project: o/r\nstack:\n  style: gh-stack\n",
    )?;
    git(&source, &["commit", "-q", "-am", "stack"])?;
    git(
        &world.root.join(".bare/app.git"),
        &["fetch", "-q", "origin"],
    )?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    let log = world.root.join("gh.log");
    let reply = world.root.join("reply.json");
    let answer = |repository: &str| -> Res<()> {
        github(&world, repository)?;
        exe::write(
            &world.root.join("bin/gh"),
            format!(
                "#!/bin/sh\necho \"$1 $2 $3 $4 $5\" >> '{}'\nexec cat '{}'\n",
                log.display(),
                reply.display()
            ),
        )?;

        Ok(())
    };
    let tick = || run(&world, &server, &["tick", "epic"]);
    let pr = |number: u32, state: &str| {
        format!(
            r#"{{"nodes":[{{"number":{number},"state":"{state}","headRefOid":"abc","isCrossRepository":false}}]}}"#
        )
    };
    answer("{}")?;
    run(
        &world,
        &server,
        &["create", "epic", "--mode", "pr", "--file", &list],
    )?;
    tick()?;

    answer(&format!(r#"{{"h0":{}}}"#, pr(9, "OPEN")))?;
    tick()?;
    assert_eq!(started(&world), "app 5\napp 6 on 5-work\n");

    let both = |first: &str| {
        format!(
            r#"{{"i9":{{"number":9,"state":"{first}","headRefOid":"abc","baseRefName":"main","mergeCommit":{{"oid":"m9"}}}},"h0":{}}}"#,
            pr(10, "OPEN")
        )
    };
    answer(&both("OPEN"))?;
    tick()?;
    tick()?;
    answer(&both("MERGED"))?;
    let ran = tick()?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    let calls = std::fs::read_to_string(&log)?;
    assert_eq!(calls.matches("stack link 9 10").count(), 1, "{calls}");
    assert!(calls.contains("pr edit 10 --base main"), "{calls}");

    Ok(())
}

#[test]
fn a_loop_gives_a_waiting_items_place_to_the_next() -> Res<()> {
    let server = server()?;
    let world = fixture()?;

    let made = run(
        &world,
        &server,
        &["loop", "app#5", "app#6", "--at-once", "1"],
    )?;
    assert_eq!(made.code, 0, "{}", made.err);
    for _ in 0..2 {
        let ran = run(&world, &server, &["tick", "loop"])?;
        assert_eq!(ran.code, 0, "{}", ran.err);
    }
    assert_eq!(started(&world), "app 5\n");

    let agents = world.root.join(".overbridge/agent");
    std::fs::create_dir_all(&agents)?;
    std::fs::write(agents.join("w-5.json"), r#"{"state":"waiting"}"#)?;
    let ran = run(&world, &server, &["tick", "loop"])?;
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(started(&world), "app 5\napp 6\n");

    Ok(())
}

#[test]
fn the_watch_starts_nothing_while_it_is_off() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &list])?;
    std::fs::write(
        world.root.join("config.yml"),
        "version: 1\nwatch:\n  enabled: false\n",
    )?;

    let ran = drive_opts(
        &world,
        None,
        &args(&["watch", "effect", "armada"]),
        Opts {
            obd: Some(&server.api),
            ..Opts::default()
        },
    )?;

    assert_eq!((ran.code, started(&world).as_str()), (0, ""), "{}", ran.err);

    Ok(())
}

#[test]
fn a_retry_starts_again_and_one_bad_issue_stops_nothing() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &list])?;
    run(&world, &server, &["tick", "epic"])?;
    let closed = r#"{"h0":{"nodes":[{"number":9,"state":"CLOSED","headRefOid":"abc","isCrossRepository":false}]},"i6":null}"#;
    github(&world, closed)?;
    // gh exits 1 on a missing issue while still answering for the rest
    exe::write(
        &world.root.join("bin/gh"),
        format!(
            "#!/bin/sh\ncat '{}'\nexit 1\n",
            world.root.join("reply.json").display()
        ),
    )?;
    run(&world, &server, &["tick", "epic"])?;

    let retried = run(&world, &server, &["retry", "epic", "5"])?;
    assert_eq!(retried.code, 0, "{}", retried.err);
    let record = std::fs::read(world.root.join(".overbridge/armada/epic.json"))?;
    let record: serde_json::Value = serde_json::from_slice(&record)?;
    assert_eq!(record["workspaces"], serde_json::json!(["w-5"]), "{record}");
    run(&world, &server, &["tick", "epic"])?;

    assert_eq!(started(&world), "app 5\napp 5\n");

    Ok(())
}

#[test]
fn removing_an_armada_thaws_what_it_blocked() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    std::fs::write(world.root.join("as-w1"), "")?;
    std::fs::write(
        world.root.join("list.json"),
        r#"{"repo":"app","items":[{"id":5},{"id":6}]}"#,
    )?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &list])?;
    run(&world, &server, &["tick", "epic"])?;
    drive_with(
        &world,
        Some("w1"),
        None,
        &["blocked", "--on", "6", "--why", "needs the schema"],
    )?;

    let removed = run(&world, &server, &["rm", "epic"])?;

    assert_eq!(removed.code, 0, "{}", removed.err);
    let inbox = Command::new("grep")
        .args(["-rl", "no longer tracks app#5"])
        .arg(world.root.join(".overbridge"))
        .output()?;
    assert!(inbox.status.success(), "{}", removed.out);

    Ok(())
}

#[test]
fn removing_an_armada_with_its_workspaces_removes_them() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    std::fs::write(
        world.root.join("list.json"),
        r#"{"repo":"app","items":[{"id":5},{"id":6}]}"#,
    )?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &list])?;
    run(&world, &server, &["tick", "epic"])?;

    let started = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;
    assert!(started.contains("w-5"), "{started}");

    let removed = run(&world, &server, &["rm", "epic", "--workspaces"])?;

    assert_eq!(removed.code, 0, "{}", removed.err);
    let state = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;
    assert!(!state.contains("w-5"), "{state}{}", removed.out);
    assert_eq!(removed.out.trim_end(), "removed armada epic");

    Ok(())
}

#[test]
fn removing_an_armada_keeps_only_a_workspace_iceboxed_by_hand() -> Res<()> {
    let cases = [
        (serde_json::json!({ "reason": "mine" }), true),
        (
            serde_json::json!({ "reason": "blocked", "blocked": { "on": "app#9" } }),
            true,
        ),
        (
            serde_json::json!({ "reason": "blocked", "blocked": { "armada": "epic" } }),
            false,
        ),
    ];
    for (mark, stays) in cases {
        let server = server()?;
        let world = fixture()?;
        std::fs::write(
            world.root.join("list.json"),
            r#"{"repo":"app","items":[{"id":5}]}"#,
        )?;
        let list = world.root.join("list.json").to_string_lossy().into_owned();
        run(&world, &server, &["create", "epic", "--file", &list])?;
        run(&world, &server, &["tick", "epic"])?;
        let path = world.root.join(".overbridge/state.json");
        let mut state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
        state["workspaces"]["w-5"]["iceboxed"] = mark;
        std::fs::write(&path, state.to_string())?;

        let removed = run(&world, &server, &["rm", "epic", "--workspaces"])?;

        assert_eq!(removed.code, 0, "{}", removed.err);
        assert_eq!(
            removed.out.contains("kept w-5: iceboxed"),
            stays,
            "{}",
            removed.out
        );
        let state = std::fs::read_to_string(&path)?;
        assert_eq!(state.contains("w-5"), stays, "{state}");
    }

    Ok(())
}

#[test]
fn only_the_orchestration_tab_manages_without_a_workspace_name() -> Res<()> {
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    let root = world.root.to_string_lossy().into_owned();
    let own = format!("{root}/fake-ob");
    let create = |name: &str| {
        drive(
            &world,
            None,
            &args(&["armada", "create", "epic", "--file", &list]),
            &[
                ("OVERBRIDGE_SELF", own.as_str()),
                ("CLAUDECODE", "1"),
                ("OVERBRIDGE_TAB", "@root"),
                ("OVERBRIDGE_NAME", name),
            ],
        )
    };

    let named = create("w1")?;
    assert_eq!(named.code, 1, "{}", named.out);
    assert!(named.err.contains("only the user"), "{}", named.err);

    // a workspace agent that blanks its name still runs under its workspace's supervisor
    let pid = std::process::id();
    let meta = world.root.join(".overbridge");
    ob_pty::supervise::write_launcher(
        &meta,
        "w1",
        ob_pty::supervise::Launcher { pid, child: pid },
    )?;
    let supervised = create("")?;
    assert_eq!(supervised.code, 1, "{}", supervised.out);
    assert!(
        supervised.err.contains("only the user"),
        "{}",
        supervised.err
    );
    ob_pty::supervise::clear_launcher(&meta, "w1", pid);

    let orchestrator = create("")?;
    assert_eq!(orchestrator.code, 0, "{}", orchestrator.err);

    Ok(())
}

/// Make `gh` answer a read of the branch `parent` with `carriers`, and any other with `child`.
fn github_stacked(world: &World, child: &str, carriers: &str) -> Res<()> {
    for (name, repository) in [("child.json", child), ("carriers.json", carriers)] {
        std::fs::write(
            world.root.join(name),
            format!(r#"{{"data":{{"repository":{repository}}}}}"#),
        )?;
    }
    let root = world.root.display();
    exe::write(
        &world.root.join("bin/gh"),
        format!(
            "#!/bin/sh\ncase \"$*\" in *'headRefName:\"parent\"'*) exec cat '{root}/carriers.json';; esac\nexec cat '{root}/child.json'\n"
        ),
    )?;

    Ok(())
}

/// The child's PR merged into its blocker's branch: it counts as merged only when that branch landed with it.
#[test]
fn a_pr_merged_into_a_branch_is_merged_only_once_that_branch_landed_it() -> Res<()> {
    for (carried, want) in [
        ("kept", "merged"),
        ("rebased", "merged"),
        ("none", "stalled"),
        ("on-default", "merged"),
        ("offline", "merged"),
        ("unfetched", "pr-open"),
    ] {
        let server = server()?;
        let world = fixture()?;
        std::fs::write(
            world.root.join("list.json"),
            r#"{"repo":"app","items":[{"id":5}]}"#,
        )?;
        let list = world.root.join("list.json").to_string_lossy().into_owned();
        run(&world, &server, &["create", "epic", "--file", &list])?;
        run(&world, &server, &["tick", "epic"])?;
        let bare = world.root.join(".bare/app.git");
        let source = world.root.with_file_name("root.src");
        // the child's commit, and the same patch again on a parent branch that was rebased
        git(&source, &["switch", "-q", "-c", "child"])?;
        std::fs::write(source.join("child.txt"), "change\n")?;
        git(&source, &["add", "child.txt"])?;
        git(&source, &["commit", "-q", "-m", "child"])?;
        git(&source, &["switch", "-q", "-c", "rebased", "HEAD~1"])?;
        git(&source, &["commit", "-q", "--allow-empty", "-m", "moved"])?;
        git(&source, &["cherry-pick", "child"])?;
        if carried == "on-default" {
            git(&source, &["branch", "-q", "-f", "main", "child"])?;
        }
        let from = source.to_string_lossy().into_owned();
        git(&bare, &["fetch", "-q", &from, "child", "rebased"])?;
        if carried == "offline" {
            git(&bare, &["remote", "set-url", "origin", "/nowhere"])?;
        }
        let oid = |name: &str| -> Res<String> {
            let found = Command::new("git")
                .arg("-C")
                .arg(&source)
                .args(["rev-parse", name])
                .output()?;

            Ok(String::from_utf8(found.stdout)?.trim().to_owned())
        };
        let (commit, moved) = (oid("child")?, oid("rebased")?);
        let landed_as = if carried == "unfetched" {
            "0000000000000000000000000000000000000001"
        } else {
            &commit
        };
        let head = if carried == "rebased" {
            &moved
        } else {
            &commit
        };
        let child = format!(
            r#"{{"h0":{{"nodes":[{{"number":9,"state":"MERGED","headRefOid":"abc","baseRefName":"parent","mergeCommit":{{"oid":"{landed_as}"}},"isCrossRepository":false}}]}}}}"#
        );
        let parent = format!(
            r#"{{"h0":{{"nodes":[{{"number":8,"state":"MERGED","headRefOid":"{head}","baseRefName":"main","mergeCommit":{{"oid":"m8"}},"isCrossRepository":false}}]}}}}"#
        );
        github_stacked(
            &world,
            &child,
            if carried == "none" || carried == "on-default" {
                r#"{"h0":{"nodes":[]}}"#
            } else {
                &parent
            },
        )?;

        let ran = run(&world, &server, &["tick", "epic"])?;
        assert_eq!(ran.code, 0, "{}", ran.err);
        assert_eq!(
            ran.out.contains("cannot tell whether it landed"),
            carried == "unfetched",
            "{carried}: {}",
            ran.out
        );
        let status = run(&world, &server, &["status", "epic", "--json"])?;
        let armadas: serde_json::Value = serde_json::from_str(&status.out)?;

        assert_eq!(
            armadas[0]["items"][0]["status"], want,
            "{carried}: {}",
            status.out
        );
    }

    Ok(())
}

/// `run` on a build that takes breaking changes, where a pause stops the work in flight.
fn run_next(world: &World, server: &FakeObd, words: &[&str]) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let own = format!("{root}/fake-ob");
    let path = format!("{root}/bin:{}", std::env::var("PATH").unwrap_or_default());
    let mut all = vec!["armada"];
    all.extend_from_slice(words);

    drive_opts(
        world,
        None,
        &args(&all),
        Opts {
            extra: &[
                ("OVERBRIDGE_SELF", own.as_str()),
                ("PATH", path.as_str()),
                ("OVERBRIDGE_NEXT", "1"),
            ],
            obd: Some(&server.api),
            ..Opts::default()
        },
    )
}

fn icebox_of(world: &World, ws: &str) -> Res<serde_json::Value> {
    let text = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;
    let state: serde_json::Value = serde_json::from_str(&text)?;

    Ok(state
        .pointer(&format!("/workspaces/{ws}/iceboxed/reason"))
        .cloned()
        .unwrap_or_default())
}

#[test]
fn a_pause_freezes_running_work_and_a_resume_thaws_only_that() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    std::fs::write(
        world.root.join("list.json"),
        r#"{"repo":"app","items":[{"id":5},{"id":6}]}"#,
    )?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run_next(&world, &server, &["create", "epic", "--file", &list])?;
    run_next(&world, &server, &["tick", "epic"])?;
    // app#5's PR opens, which frees the one place an armada has with no server to ask
    github(
        &world,
        r#"{"h0":{"nodes":[{"number":9,"state":"OPEN","headRefOid":"abc","isCrossRepository":false}]}}"#,
    )?;
    run_next(&world, &server, &["tick", "epic"])?;
    github(&world, "{}")?;
    run_next(&world, &server, &["tick", "epic"])?;
    assert_eq!(started(&world), "app 5\napp 6\n");
    // one the user froze before the pause
    let state = world.root.join(".overbridge/state.json");
    let mut held: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state)?)?;
    held.pointer_mut("/workspaces/w-5")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("no w-5")?
        .insert(
            "iceboxed".to_owned(),
            serde_json::json!({"since": "2026-01-01T00:00:00.000Z", "reason": "frozen"}),
        );
    std::fs::write(&state, held.to_string())?;

    run_next(&world, &server, &["pause", "epic"])?;
    let ran = run_next(&world, &server, &["tick", "epic"])?;

    assert_eq!(icebox_of(&world, "w-6")?, "armada-paused", "{}", ran.out);

    run_next(&world, &server, &["resume", "epic"])?;
    let ran = run_next(&world, &server, &["tick", "epic"])?;

    assert_eq!(
        (icebox_of(&world, "w-6")?, icebox_of(&world, "w-5")?),
        (serde_json::Value::Null, serde_json::json!("frozen")),
        "{}",
        ran.out
    );
    let inbox = Command::new("grep")
        .args(["-rl", "Armada epic resumed"])
        .arg(world.root.join(".overbridge"))
        .output()?;
    assert!(inbox.status.success(), "{}", ran.out);

    Ok(())
}

#[test]
fn a_retried_removal_starts_the_paused_agent_the_first_one_could_not() -> Res<()> {
    let server = server()?;
    let deaf = FakeObd::serving(&[])?;
    let world = fixture()?;
    std::fs::write(
        world.root.join("list.json"),
        r#"{"repo":"app","items":[{"id":5}]}"#,
    )?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run_next(&world, &server, &["create", "epic", "--file", &list])?;
    run_next(&world, &server, &["tick", "epic"])?;
    run_next(&world, &server, &["pause", "epic"])?;
    run_next(&world, &server, &["tick", "epic"])?;
    // one the removal keeps, so it has to carry on
    let path = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    state["workspaces"]["w-5"]["admin"] = serde_json::json!(true);
    std::fs::write(&path, state.to_string())?;

    let failed = run_next(&world, &deaf, &["rm", "epic", "--workspaces"])?;
    run_next(&world, &server, &["tick", "epic"])?;
    let before = server.typed().len();
    let retried = run_next(&world, &server, &["rm", "epic", "--workspaces"])?;

    let started: Vec<String> = server.typed()[before..]
        .iter()
        .map(|(path, _)| path.clone())
        .collect();
    assert_eq!(
        (failed.code, retried.code, started),
        (1, 0, vec!["/agent/ensure/w-5".to_owned()]),
        "{}{}",
        failed.err,
        retried.err
    );

    Ok(())
}

#[test]
fn a_resume_whose_agent_did_not_start_starts_it_on_the_next_pass() -> Res<()> {
    let server = server()?;
    let deaf = FakeObd::serving(&["/session/workspace/w-5/reap"])?;
    let world = fixture()?;
    std::fs::write(
        world.root.join("list.json"),
        r#"{"repo":"app","items":[{"id":5}]}"#,
    )?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run_next(&world, &server, &["create", "epic", "--file", &list])?;
    run_next(&world, &server, &["tick", "epic"])?;
    run_next(&world, &server, &["pause", "epic"])?;
    run_next(&world, &server, &["tick", "epic"])?;
    run_next(&world, &server, &["resume", "epic"])?;

    let failed = run_next(&world, &deaf, &["tick", "epic"])?;
    let before = server.typed().len();
    let next = run_next(&world, &server, &["tick", "epic"])?;

    let started: Vec<String> = server.typed()[before..]
        .iter()
        .map(|(path, _)| path.clone())
        .collect();
    assert_eq!(started, ["/agent/ensure/w-5"], "{}{}", failed.err, next.err);

    Ok(())
}

/// An armada of app#5 whose workspace a pause has frozen.
fn frozen(world: &World, server: &FakeObd) -> Res<()> {
    std::fs::write(
        world.root.join("list.json"),
        r#"{"repo":"app","items":[{"id":5},{"id":6,"after":[5]}]}"#,
    )?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run_next(world, server, &["create", "epic", "--file", &list])?;
    for words in [["tick", "epic"], ["pause", "epic"], ["tick", "epic"]] {
        run_next(world, server, &words)?;
    }

    Ok(())
}

fn asked_since(server: &FakeObd, before: usize) -> Vec<String> {
    server
        .typed()
        .iter()
        .skip(before)
        .map(|(path, _)| path.clone())
        .collect()
}

#[test]
fn a_drop_whose_agent_did_not_start_can_be_dropped_again() -> Res<()> {
    let server = server()?;
    let deaf = FakeObd::serving(&[])?;
    let world = fixture()?;
    frozen(&world, &server)?;

    let failed = run_next(&world, &deaf, &["drop", "epic", "5"])?;
    let before = server.typed().len();
    let retried = run_next(&world, &server, &["drop", "epic", "5"])?;

    assert_eq!(
        (failed.code, retried.code, asked_since(&server, before)),
        (1, 0, vec!["/agent/ensure/w-5".to_owned()]),
        "{}{}",
        failed.err,
        retried.err
    );

    Ok(())
}

#[test]
fn a_resume_that_died_after_leaving_the_icebox_starts_the_agent() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    frozen(&world, &server)?;
    run_next(&world, &server, &["resume", "epic"])?;
    // what a pass killed between dropping the mark and starting the agent leaves behind
    let path = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    state["workspaces"]["w-5"]
        .as_object_mut()
        .ok_or("no w-5")?
        .remove("iceboxed");
    std::fs::write(&path, state.to_string())?;
    let before = server.typed().len();

    let ran = run_next(&world, &server, &["tick", "epic"])?;

    assert_eq!(
        asked_since(&server, before),
        ["/agent/ensure/w-5"],
        "{}{}",
        ran.out,
        ran.err
    );

    Ok(())
}

/// An `icebox` that reads the record now is refused, since the removal has claimed it.
#[test]
fn removing_an_armada_marks_a_workspace_removing_while_it_removes_it() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    frozen(&world, &server)?;
    // a hook runs in the worktree, which the fake start does not make
    let tree = world.root.join("w-5/app").to_string_lossy().into_owned();
    git(
        &world.root.join(".bare/app.git"),
        &["worktree", "add", "-q", "-b", "5-work", &tree, "main"],
    )?;
    let root = world.root.display();
    std::fs::write(
        world.root.join("config.yml"),
        format!(
            "defaults:\n  hooks:\n    pre-remove:\n      - 'jq -r .workspaces.\\\"w-5\\\".removing.cause {root}/.overbridge/state.json > {root}/cause'\n"
        ),
    )?;

    let removed = run_next(&world, &server, &["rm", "epic", "--workspaces"])?;

    assert_eq!(
        std::fs::read_to_string(world.root.join("cause")).unwrap_or_default(),
        "armada\n",
        "{}{}",
        removed.out,
        removed.err
    );

    Ok(())
}

#[test]
fn a_removal_confirmed_for_a_replaced_armada_removes_nothing() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    frozen(&world, &server)?;

    let removed = run_next(
        &world,
        &server,
        &["rm", "epic", "--workspaces", "--created", "1"],
    )?;

    assert_eq!(removed.code, 1, "{}", removed.out);
    assert!(removed.err.contains("was replaced"), "{}", removed.err);
    let state = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;
    assert!(state.contains("w-5"), "{state}");

    Ok(())
}

#[test]
fn removing_an_armada_starts_no_agent_in_a_workspace_already_being_removed() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    frozen(&world, &server)?;
    let path = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    state["workspaces"]["w-5"]
        .as_object_mut()
        .ok_or("no w-5")?
        .insert(
            "removing".to_owned(),
            serde_json::json!({"since": "2027-01-01T00:00:00Z", "pid": std::process::id()}),
        );
    std::fs::write(&path, state.to_string())?;
    let before = server.typed().len();

    let ran = run_next(&world, &server, &["rm", "epic", "--workspaces"])?;

    assert_eq!(
        asked_since(&server, before),
        Vec::<String>::new(),
        "{}{}",
        ran.out,
        ran.err
    );

    Ok(())
}

#[test]
fn without_next_major_a_pause_only_holds_new_starts() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &list])?;
    run(&world, &server, &["tick", "epic"])?;

    run(&world, &server, &["pause", "epic"])?;
    run(&world, &server, &["tick", "epic"])?;

    assert_eq!(icebox_of(&world, "w-5")?, serde_json::Value::Null);

    Ok(())
}

#[test]
fn a_watch_effect_leaves_a_paused_armadas_workspace_alone() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run_next(&world, &server, &["create", "epic", "--file", &list])?;
    run_next(&world, &server, &["tick", "epic"])?;
    run_next(&world, &server, &["pause", "epic"])?;

    let ran = drive_opts(
        &world,
        None,
        &args(&["watch", "effect", "wake-deliver"]),
        Opts {
            extra: &[("OVERBRIDGE_NEXT", "1")],
            stdin: r#"{"ws":"w-5","prompt":"fix CI"}"#,
            obd: Some(&server.api),
            ..Opts::default()
        },
    )?;

    assert!(ran.out.contains("armada epic is paused"), "{}", ran.out);

    let ran = drive_opts(
        &world,
        None,
        &args(&["watch", "effect", "remove"]),
        Opts {
            extra: &[("OVERBRIDGE_NEXT", "1")],
            stdin: r#"{"ws":"w-5"}"#,
            obd: Some(&server.api),
            ..Opts::default()
        },
    )?;

    assert!(ran.out.contains("armada epic is paused"), "{}", ran.out);

    Ok(())
}

/// What a ticket `id` filed by the agent of `ws` is told of its armada.
fn filed(world: &World, ws: &str, id: &str) -> Option<String> {
    let env = ob_cli::Env {
        root: world.root.clone(),
        cwd: world.root.clone(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let dir = world.root.join(ws).join("app");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let ticket = ob_work::Filed {
        dir: &dir,
        id,
        title: "A follow-up",
        parent: None,
    };

    ob_life::follow_up(
        &env,
        &ticket,
        &mut ob_life::Io {
            bots: BOTS,
            forge: ob_provider_github_run::FORGE,
            now_ms: 4_000_000_000_000,
            out: &mut out,
            err: &mut err,
            var: &|key| match key {
                "OVERBRIDGE_NAME" => Some(ws.to_owned()),
                "CLAUDECODE" => Some("1".to_owned()),
                _ => None,
            },
            obd: None,
            stdin: &String::new,
            providers: ob_provider::registry![],
            trackers: &[],
            items: &[],
            tops: &[],
            before_window: &|| Ok(()),
        },
    )
}

#[test]
fn a_ticket_filed_by_an_armada_agent_joins_it_also_after_it_closed() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &list])?;
    run(&world, &server, &["tick", "epic"])?;

    assert_eq!(filed(&world, "w1", "8"), None);
    assert_eq!(
        filed(&world, "w-5", "9").as_deref(),
        Some("added app#9 to armada epic, after app#5")
    );

    github(
        &world,
        r#"{"h0":{"nodes":[{"number":9,"state":"MERGED","baseRefName":"main","mergeCommit":{"oid":"m9"},"headRefOid":"abc","isCrossRepository":false}]},"i6":{"__typename":"Issue","state":"CLOSED","stateReason":"COMPLETED"},"i9":{"__typename":"Issue","state":"CLOSED","stateReason":"COMPLETED"}}"#,
    )?;
    for _ in 0..4 {
        run(&world, &server, &["tick"])?;
    }
    assert_eq!(run(&world, &server, &["ls"])?.out, "");

    assert_eq!(
        filed(&world, "w-5", "10").as_deref(),
        Some("reopened it and added app#10 to armada epic, after app#5")
    );
    let status = run(&world, &server, &["status", "epic"])?;
    assert!(status.out.contains("app#10  pending"), "{}", status.out);
    assert!(!status.out.contains("closed"), "{}", status.out);

    Ok(())
}

#[test]
fn a_ticket_for_a_closed_armada_whose_name_was_taken_is_reported() -> Res<()> {
    let server = server()?;
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &list])?;
    run(&world, &server, &["tick", "epic"])?;
    github(
        &world,
        r#"{"h0":{"nodes":[{"number":9,"state":"MERGED","baseRefName":"main","mergeCommit":{"oid":"m9"},"headRefOid":"abc","isCrossRepository":false}]},"i6":{"__typename":"Issue","state":"CLOSED","stateReason":"COMPLETED"}}"#,
    )?;
    for _ in 0..3 {
        run(&world, &server, &["tick"])?;
    }
    std::fs::write(
        world.root.join("other.json"),
        r#"{"repo":"app","items":[{"id":70}]}"#,
    )?;
    let other = world.root.join("other.json").to_string_lossy().into_owned();
    run(&world, &server, &["create", "epic", "--file", &other])?;

    let told = filed(&world, "w-5", "9");

    assert_eq!(
        told.as_deref(),
        Some("9 filed by w-5 was not added to armada epic: a new armada took the name epic")
    );
    let inbox = std::fs::read_to_string(world.root.join(".overbridge/inbox/@root.json"))?;
    assert!(inbox.contains("was not added to armada epic"), "{inbox}");

    Ok(())
}
