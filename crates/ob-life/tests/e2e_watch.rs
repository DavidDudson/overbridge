//! `watch wake` refusals and the `watch effect` kinds, each checked before anything is sent.

mod common;
mod tmux;

use common::{Res, drive, drive_with, world};
use ob_mux::exec::System;
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;
use tmux::{Server, args};

fn wake(reference: &str) -> Res<(i32, String, String)> {
    let world = world("send")?;
    let mux = Client::new(System::default(), Options::default());
    let words = ["watch".to_owned(), "wake".to_owned(), reference.to_owned()];
    let ran = drive(&world, None, &words, &mux, &[])?;

    Ok((ran.code, ran.out, ran.err))
}

#[test]
fn a_reference_that_is_not_a_pr_is_refused() -> Res<()> {
    assert_eq!(
        wake("nonsense")?,
        (
            1,
            String::new(),
            "overbridge: not a PR reference: nonsense; pass owner/repo#number".to_owned()
        )
    );

    Ok(())
}

#[test]
fn a_pr_missing_from_the_prs_list_is_refused() -> Res<()> {
    assert_eq!(
        wake("o/r#7")?,
        (
            1,
            String::new(),
            "overbridge: o/r#7 is not open on the @prs list; refresh it with r first".to_owned()
        )
    );

    Ok(())
}

#[test]
fn an_idle_local_review_workspace_is_iceboxed() -> Res<()> {
    let server = Server::start("local-review");
    let world = world("send")?;
    let meta = world.root.join(".overbridge");
    let head = std::process::Command::new("git")
        .args([
            "-C",
            &world.root.join("w2/app").display().to_string(),
            "rev-parse",
            "HEAD",
        ])
        .output()?;
    let sha = String::from_utf8(head.stdout)?.trim().to_owned();
    let state_file = meta.join("state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["localReview"] = serde_json::json!({"summary": "s", "at": "2026-01-01T00:00:00.000Z", "heads": {"app": sha}});
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    std::fs::create_dir_all(meta.join("agent"))?;
    let now = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis(),
    )?;

    std::fs::write(
        meta.join("agent/w2.json"),
        format!(r#"{{"state":"idle","at":{}}}"#, now - 7_200_000),
    )?;

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "local-review"]),
        &server.client("ob"),
        &[],
        "{}",
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    assert_eq!(
        ran.out.trim(),
        r#"{"ok":true,"value":["w2"]}"#,
        "{}",
        ran.err
    );
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"]["reason"],
        "local review"
    );

    Ok(())
}

/// A `gh` that answers every call with `reply`, put first on `PATH`.
fn fake_gh(dir: &std::path::Path, reply: &str) -> Res<String> {
    use std::os::unix::fs::PermissionsExt;

    let bin = dir.join("bin");

    std::fs::create_dir_all(&bin)?;
    let script = bin.join("gh");

    std::fs::write(&script, format!("#!/bin/sh\ncat <<'EOF'\n{reply}\nEOF\n"))?;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;

    Ok(format!("{}:{}", bin.display(), std::env::var("PATH")?))
}

#[test]
fn a_blocker_pr_that_does_not_exist_is_marked_gone() -> Res<()> {
    let world = world("send")?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["iceboxed"] = serde_json::json!({
        "since": "2026-12-01T00:00:00.000Z",
        "blocked": {"onPr": {"slug": "o/r", "pr": 7}}
    });
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    let path = fake_gh(&world.root, r#"{"data":{"repository":{"i7":null}}}"#)?;
    let mux = Client::new(System::default(), Options::default());
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "blockers"]),
        &mux,
        &[("PATH", &path)],
        "{}",
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    assert_eq!(ran.out, r#"{"ok":true,"value":true}"#, "{}", ran.err);
    assert_eq!(
        ran.err,
        "w2 stays frozen: o/r#7 does not exist; `overbridge thaw w2` or block it on something else"
    );
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"]["blocked"]["gone"]["why"],
        "o/r#7 does not exist"
    );

    Ok(())
}

#[test]
fn a_blocker_pr_that_cannot_be_read_is_left_alone() -> Res<()> {
    let world = world("send")?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["iceboxed"] = serde_json::json!({
        "since": "2026-12-01T00:00:00.000Z",
        "blocked": {"onPr": {"slug": "o/r", "pr": 7}}
    });
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    let path = fake_gh(&world.root, "not json")?;
    let mux = Client::new(System::default(), Options::default());
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "blockers"]),
        &mux,
        &[("PATH", &path)],
        "{}",
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    assert_eq!(ran.out, r#"{"ok":true,"value":true}"#, "{}", ran.err);
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"]["blocked"].get("gone"),
        None
    );

    Ok(())
}

/// Turn on `review-env` in the root config and write the reviews list as read at `at` with `rows`.
fn review_world(at: u64, rows: &serde_json::Value) -> Res<common::World> {
    let world = world("send")?;
    let meta = world.root.join(".overbridge");

    std::fs::write(
        world.root.join("config.yml"),
        "review-env:\n  enabled: true\n",
    )?;
    std::fs::write(
        meta.join("prlist-reviews.json"),
        serde_json::to_string(&serde_json::json!({"at": at, "rows": rows}))?,
    )?;

    Ok(world)
}

fn now_ms() -> Res<u64> {
    Ok(u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis(),
    )?)
}

#[test]
fn a_stale_reviews_list_finishes_nothing() -> Res<()> {
    let world = review_world(1, &serde_json::json!([]))?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["review"] = serde_json::json!({
        "slug": "o/r", "pr": 7, "status": "posted", "since": "2026-12-01T00:00:00.000Z"
    });
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    let mux = Client::new(System::default(), Options::default());
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "reviews"]),
        &mux,
        &[],
        "{}",
    )?;

    assert_eq!(
        ran.out,
        r#"{"ok":true,"value":{"opened":[],"refreshed":[],"removed":[],"failed":[],"log":[]}}"#,
        "{}",
        ran.err
    );

    Ok(())
}

#[test]
fn review_env_off_does_nothing() -> Res<()> {
    let world = world("send")?;
    let mux = Client::new(System::default(), Options::default());
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "reviews"]),
        &mux,
        &[],
        "{}",
    )?;

    assert_eq!(ran.out, r#"{"ok":true,"value":null}"#, "{}", ran.err);

    Ok(())
}

#[test]
fn a_posted_review_whose_request_is_gone_is_removed_unless_it_holds_work() -> Res<()> {
    let world = review_world(now_ms()?, &serde_json::json!([]))?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["review"] = serde_json::json!({
        "slug": "o/r", "pr": 7, "status": "posted", "since": "2026-12-01T00:00:00.000Z"
    });
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    let mux = Client::new(System::default(), Options::default());
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "reviews"]),
        &mux,
        &[],
        "{}",
    )?;
    let value: serde_json::Value = serde_json::from_str(&ran.out)?;

    assert_eq!(
        value["value"]["log"],
        serde_json::json!(["w2 has uncommitted changes or unpushed commits; not removing"]),
        "{}",
        ran.err
    );

    Ok(())
}

const WAKE_ID: &str = "check-result:1-2:1i1gwwg";

/// A world whose `w2` queued one check that passed, as a wake file of batch `1-2`.
fn wake_world(ws: &str) -> Res<common::World> {
    let world = world("send")?;
    let dir = world.root.join(".overbridge/check-wake");

    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join(format!("{ws}.json")),
        r#"{"batches":[{"id":"1-2","createdAtMs":1,"entries":[{"repo":"app","command":"lint","stamp":"s","passDir":"","result":{"exit":0,"outcome":"passed","tail":"ok","endedAtMs":5}}]}]}"#,
    )?;

    Ok(world)
}

fn run_wake(world: &common::World) -> Res<common::Ran> {
    let mux = Client::new(System::default(), Options::default());

    drive_with(
        world,
        None,
        &args(&["watch", "effect", "pre"]),
        &mux,
        &[],
        "{}",
    )
}

fn inbox_events(world: &common::World, ws: &str) -> Res<serde_json::Value> {
    let text = std::fs::read_to_string(world.root.join(format!(".overbridge/inbox/{ws}.json")))?;

    Ok(serde_json::from_str::<serde_json::Value>(&text)?["events"].clone())
}

#[test]
fn the_wake_of_a_workspace_that_is_gone_is_dropped() -> Res<()> {
    let world = wake_world("ghost")?;
    let ran = run_wake(&world)?;

    assert_eq!(
        ran.out.trim(),
        r#"{"ok":true,"value":{"woken":[]}}"#,
        "{}",
        ran.err
    );
    assert!(
        ran.err
            .contains("check wake for ghost: dropped 0 queued checks"),
        "{}",
        ran.err
    );
    assert!(
        !world
            .root
            .join(".overbridge/check-wake/ghost.json")
            .exists()
    );

    Ok(())
}

#[test]
fn a_refused_delivery_keeps_its_event_and_backs_off() -> Res<()> {
    let world = wake_world("w2")?;
    let ran = run_wake(&world)?;
    let events = inbox_events(&world, "w2")?;
    let report = std::fs::read_dir(world.root.join(".overbridge/tmp/w2/check-wake"))?
        .next()
        .ok_or("no report file")??;

    assert_eq!(
        ran.out.trim(),
        r#"{"ok":true,"value":{"woken":[]}}"#,
        "{}",
        ran.err
    );
    assert!(
        ran.err
            .contains("check wake for w2: no tmux session to open w2 in"),
        "{}",
        ran.err
    );
    assert_eq!(events[0]["id"], WAKE_ID);
    assert_eq!(events[0]["summary"], "queued checks finished: 1/1 passed");
    assert_eq!(events[0]["attempts"], 1);
    assert!(events[0]["retryAtMs"].is_u64());
    assert!(events[0].get("readAtMs").is_none());
    assert_eq!(
        std::fs::read_to_string(report.path())?,
        "passed: overbridge check app -- lint\nok\n"
    );
    assert!(world.root.join(".overbridge/check-wake/w2.json").exists());

    Ok(())
}

#[test]
fn typing_stops_at_the_eighth_refusal() -> Res<()> {
    let world = wake_world("w2")?;
    let inbox = world.root.join(".overbridge/inbox");

    std::fs::create_dir_all(&inbox)?;
    std::fs::write(
        inbox.join("w2.json"),
        format!(
            r#"{{"events":[{{"id":"{WAKE_ID}","category":"check-result","priority":3,"atMs":{},"summary":"s","body":"","attempts":7,"retryAtMs":1}}]}}"#,
            now_ms()?
        ),
    )?;
    let ran = run_wake(&world)?;
    let events = inbox_events(&world, "w2")?;

    assert!(
        ran.err
            .contains("gave up typing the results after 8 refusals"),
        "{}",
        ran.err
    );
    assert_eq!(events[0]["attempts"], 8);
    assert!(events[0]["gaveUpAtMs"].is_u64());
    assert!(events[0].get("readAtMs").is_none());
    assert!(!world.root.join(".overbridge/check-wake/w2.json").exists());

    Ok(())
}

