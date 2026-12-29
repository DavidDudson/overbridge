//! `thaw` against a real tmux server and a fixture root: the workspace leaves the icebox and its tab opens continuing the agent.

mod common;
mod exe;
mod tmux;

use common::{Opts, Ran, Res, World, drive, drive_with, world};
use pretty_assertions::assert_eq;
use serde_json::Value;
use tmux::{Server, args};

fn fake_self(world: &World) -> Res<String> {
    let path = world.root.join("fake-ob");
    exe::write(&path, "#!/bin/sh\nexec sleep 60\n")?;

    Ok(path.to_string_lossy().into_owned())
}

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
    let own = fake_self(world)?;
    let home = world.root.join("home").to_string_lossy().into_owned();

    drive(
        world,
        None,
        &args(words),
        &server.client("ob"),
        &[
            ("OVERBRIDGE_SELF", own.as_str()),
            ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
            ("HOME", home.as_str()),
            ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
        ],
    )
}

fn branch_of(world: &World, repo_dir: &str) -> String {
    let out = std::process::Command::new("git")
        .args(["-C", repo_dir, "branch", "--show-current"])
        .output()
        .map(|done| String::from_utf8_lossy(&done.stdout).trim().to_owned());

    out.unwrap_or_else(|fault| format!("{}: {fault}", world.root.display()))
}

fn state(world: &World) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?)
}

fn starts(server: &Server, tab: &str) -> String {
    server
        .tmux(&[
            "list-panes",
            "-t",
            &format!("ob:{tab}"),
            "-F",
            "#{pane_start_command}",
        ])
        .stdout
}

fn windows(server: &Server) -> Vec<String> {
    server
        .tmux(&["list-windows", "-t", "ob", "-F", "#{window_name}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_thawed_workspace_leaves_the_icebox_and_its_agent_continues_on_the_handoff() -> Res<()> {
    let server = Server::start("thaw");
    session(&server)?;
    let world = world("go")?;

    let ran = run(&server, &world, &["thaw", "w4", "--prompt", "go on"])?;
    let after = state(&world)?;
    let keys: Vec<&String> = after["workspaces"]["w4"]
        .as_object()
        .map_or_default(|record| record.keys().collect());

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, "", "w4 thawed")
    );
    assert_eq!(keys, ["created", "repos"]);
    assert_eq!(windows(&server), ["@root", "w4"]);
    assert!(
        starts(&server, "w4").contains("claude w4 -- --continue -- '/read-handoff --then go on'"),
        "{}",
        starts(&server, "w4")
    );

    Ok(())
}

#[test]
fn only_a_finished_check_starts_the_thawed_agent_on_the_check_wake_role() -> Res<()> {
    let check = wake_w4(
        "wake-role-check",
        "claude",
        Some("inbox-wait"),
        "check-result",
    )?;
    let review = wake_w4(
        "wake-role-task",
        "claude",
        Some("inbox-wait"),
        "review-feedback",
    )?;
    let on_the_role = "claude w4 --role check-wake -- --continue";

    assert!(check.3.contains(on_the_role), "{check:?}");
    assert!(review.3.contains("claude w4 -- --continue"), "{review:?}");

    Ok(())
}

#[test]
fn asking_for_the_tab_of_an_iceboxed_workspace_thaws_it() -> Res<()> {
    let server = Server::start("tab");
    session(&server)?;
    let world = world("go")?;

    let ran = run(&server, &world, &["tab", "w4"])?;

    assert_eq!((ran.code, ran.err.as_str()), (0, "w4 thawed"));
    assert_eq!(state(&world)?["workspaces"]["w4"].get("iceboxed"), None);
    assert!(starts(&server, "w4").contains("claude w4 -- --continue -- /read-handoff"));

    Ok(())
}

#[test]
fn a_workspace_that_is_not_iceboxed_is_refused_and_a_bad_call_prints_the_usage() -> Res<()> {
    let server = Server::start("refused");
    session(&server)?;
    let world = world("go")?;
    let file = world.root.join(".overbridge/state.json");
    let before = std::fs::read_to_string(&file)?;

    let warm = run(&server, &world, &["thaw", "w1"])?;
    let usage = run(&server, &world, &["thaw"])?;

    assert_eq!(
        (warm.code, warm.err.as_str()),
        (1, "overbridge: w1 is not paused or iceboxed")
    );
    assert_eq!(
        (usage.code, usage.err.as_str()),
        (
            1,
            "overbridge: usage: overbridge thaw <name> [--prompt text]"
        )
    );
    assert_eq!(std::fs::read_to_string(&file)?, before);
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_thaw_restores_the_dropped_worktree_on_its_branch_scaffolds_and_opens_the_tab() -> Res<()> {
    let server = Server::start("restore");
    session(&server)?;
    let world = world("thawdrop")?;
    let tree = world.root.join("w3/app");

    let ran = run(&server, &world, &["thaw", "w3"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(branch_of(&world, &tree.to_string_lossy()), "feat/y");
    assert!(world.root.join("w3/CLAUDE.md").is_file());
    assert_eq!(state(&world)?["workspaces"]["w3"].get("iceboxed"), None);
    assert_eq!(windows(&server), ["@root", "w3"]);
    assert!(
        starts(&server, "w3").contains("claude w3 -- --continue -- /read-handoff"),
        "{}",
        starts(&server, "w3")
    );

    Ok(())
}

#[test]
fn a_thaw_whose_branch_cannot_be_checked_out_undoes_the_worktree_and_stays_iceboxed() -> Res<()> {
    let server = Server::start("undone");
    session(&server)?;
    let world = world("thawdropbad")?;
    let before = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;

    let ran = run(&server, &world, &["thaw", "w3"])?;
    let listed = std::process::Command::new("git")
        .args(["-C"])
        .arg(world.root.join(".bare/app.git"))
        .args(["worktree", "list"])
        .output()?;

    assert_eq!(ran.code, 1);
    assert!(
        ran.err.contains("overbridge: cannot thaw w3: `git -C"),
        "{}",
        ran.err
    );
    assert!(!world.root.join("w3/app").exists());
    assert!(!String::from_utf8_lossy(&listed.stdout).contains("w3/app"));
    assert_eq!(
        std::fs::read_to_string(world.root.join(".overbridge/state.json"))?,
        before
    );
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

/// Mark `w4` with `agent` and leave a two-minute-old review event, then run the waker.
///
/// `w4` is iceboxed for a `reason`, else awake, with no tab. Returns the reply, whether still iceboxed, the
/// tabs, and what `w4`'s pane started with.
fn wake_w4(
    name: &str,
    agent: &str,
    reason: Option<&str>,
    category: &str,
) -> Res<(String, bool, Vec<String>, String)> {
    let server = Server::start(name);
    session(&server)?;
    let world = world("go")?;
    let meta = world.root.join(".overbridge");
    let mut marked = state(&world)?;
    let record = marked
        .pointer_mut("/workspaces/w4")
        .and_then(Value::as_object_mut)
        .ok_or("no w4 record")?;
    record.insert("agent".to_owned(), agent.into());
    match reason {
        Some(reason) => {
            record
                .get_mut("iceboxed")
                .and_then(Value::as_object_mut)
                .ok_or("w4 is not iceboxed")?
                .insert("reason".to_owned(), reason.into());
        }
        None => {
            record.shift_remove("iceboxed");
        }
    }
    std::fs::write(
        meta.join("state.json"),
        serde_json::to_string_pretty(&marked)?,
    )?;
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis()
        .saturating_sub(120_000);
    std::fs::create_dir_all(meta.join("inbox"))?;
    std::fs::write(
        meta.join("inbox/w4.json"),
        format!(
            r#"{{"events":[{{"id":"e1","category":"{category}","priority":1,"atMs":{at},"summary":"review","body":"fix it"}}]}}"#
        ),
    )?;
    let own = fake_self(&world)?;
    let home = world.root.join("home").to_string_lossy().into_owned();

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "inbox-wake"]),
        &server.client("ob"),
        Opts {
            extra: &[
                ("OVERBRIDGE_SELF", own.as_str()),
                ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
                ("HOME", home.as_str()),
                ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
            ],
            stdin: r#"{"ws":"w4"}"#,
            ..Opts::default()
        },
    )?;
    let iceboxed = state(&world)?.pointer("/workspaces/w4/iceboxed").is_some();
    let tabs = windows(&server);
    let started = if tabs.iter().any(|tab| tab == "w4") {
        starts(&server, "w4")
    } else {
        String::new()
    };

    Ok((ran.out.trim().to_owned(), iceboxed, tabs, started))
}

#[test]
fn a_manual_thaw_of_a_stranded_workspace_drops_the_waits_that_cannot_be_met() -> Res<()> {
    let server = Server::start("stranded");
    session(&server)?;
    let world = world("go")?;
    let mut marked = state(&world)?;
    let record = marked
        .pointer_mut("/workspaces/w4")
        .and_then(Value::as_object_mut)
        .ok_or("no w4 record")?;
    record.insert(
        "iceboxed".to_owned(),
        serde_json::json!({"since": "2026-01-01T00:00:00Z", "reason": "inbox-wait"}),
    );
    record.insert(
        "waits".to_owned(),
        serde_json::json!([{"kind": "after", "since": "2026-01-01T00:00:00Z"}]),
    );
    record.insert(
        "stranded".to_owned(),
        serde_json::json!({"at": "2026-01-01T00:00:00Z", "why": "closed"}),
    );
    std::fs::write(
        world.root.join(".overbridge/state.json"),
        serde_json::to_string_pretty(&marked)?,
    )?;

    let ran = run(&server, &world, &["thaw", "w4"])?;
    let thawed = state(&world)?["workspaces"]["w4"].clone();

    assert_eq!(
        (ran.code, thawed.get("waits"), thawed.get("stranded")),
        (0, None, None),
        "{}",
        ran.err
    );

    Ok(())
}

#[test]
fn an_inbox_event_thaws_a_waiting_workspace_and_never_a_frozen_one() -> Res<()> {
    let waiting = wake_w4(
        "wake-waiting",
        "claude",
        Some("inbox-wait"),
        "review-feedback",
    )?;
    let frozen = wake_w4("wake-frozen", "claude", Some("frozen"), "review-feedback")?;

    assert_eq!(
        (waiting.0.as_str(), waiting.1, waiting.2.len()),
        (r#"{"ok":true,"value":true}"#, false, 2),
        "{waiting:?}"
    );
    assert_eq!(
        (frozen.0.as_str(), frozen.1, frozen.2.len()),
        (r#"{"ok":true,"value":false}"#, true, 1),
        "{frozen:?}"
    );

    Ok(())
}

#[test]
fn an_event_reopens_a_dead_session_on_its_conversation() -> Res<()> {
    let claude = wake_w4("wake-dead", "claude", None, "review-feedback")?;

    assert!(claude.3.contains("--continue"), "{claude:?}");

    Ok(())
}
