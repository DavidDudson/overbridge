//! `watch wake` refusals and the `watch effect` kinds, each checked before anything is sent.

mod common;
mod tmux;

use common::{Opts, Res, drive, drive_with, world};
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

/// Runs the local-review tick over an idle, marked `w2` with `approved` as its approvals: the reply and the state after it.
fn local_review_tick(name: &str, approved: serde_json::Value) -> Res<(String, serde_json::Value)> {
    let server = Server::start(name);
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

    let mark = serde_json::json!({"summary": "s", "at": "2026-01-01T00:00:00.000Z", "heads": {"app": sha}});

    state
        .pointer_mut("/workspaces/w2")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("no w2 record")?
        .insert("localReview".to_owned(), mark);
    state
        .as_object_mut()
        .ok_or("state is not a mapping")?
        .insert("reviewApproved".to_owned(), approved);
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    std::fs::create_dir_all(meta.join("agent"))?;
    let now = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis(),
    )?;

    std::fs::write(
        meta.join("agent/w2.json"),
        format!(
            r#"{{"state":"idle","at":{}}}"#,
            now.saturating_sub(7_200_000)
        ),
    )?;

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "local-review"]),
        &server.client("ob"),
        Opts {
            extra: &[],
            stdin: "{}",
            ..Opts::default()
        },
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    Ok((ran.out.trim().to_owned(), after))
}

#[test]
fn an_idle_local_review_workspace_is_iceboxed() -> Res<()> {
    let (reply, after) = local_review_tick("local-review", serde_json::json!({}))?;

    assert_eq!(reply, r#"{"ok":true,"value":["w2"]}"#);
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"]["reason"],
        "local review"
    );

    Ok(())
}

#[test]
fn an_approved_local_review_is_not_iceboxed() -> Res<()> {
    let approved = serde_json::json!({ "w2": "2026-01-01T00:00:00.000Z" });
    let (reply, after) = local_review_tick("local-review-approved", approved)?;

    assert_eq!(reply, r#"{"ok":true,"value":[]}"#);
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"],
        serde_json::Value::Null
    );

    Ok(())
}

/// A `gh` that answers every call with `reply`, put first on `PATH`.
fn fake_gh(dir: &std::path::Path, reply: &str) -> Res<String> {
    use std::os::unix::fs::PermissionsExt as _;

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
        Opts {
            extra: &[("PATH", &path)],
            stdin: "{}",
            ..Opts::default()
        },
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
        Opts {
            extra: &[("PATH", &path)],
            stdin: "{}",
            ..Opts::default()
        },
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
#[test]
fn a_blocked_cleanup_mark_is_dropped_once_its_dependency_closed() -> Res<()> {
    let world = world("send")?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["cleanup"]["reason"] = "blocked: depends on #860".into();
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    std::fs::write(
        world.root.join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:o/r.git\"\n",
    )?;
    let path = fake_gh(
        &world.root,
        r#"{"data":{"repository":{"i860":{"__typename":"Issue","number":860,"title":"t","state":"CLOSED","url":"u","labels":{"nodes":[]}}}}}"#,
    )?;
    let mux = Client::new(System::default(), Options::default());
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "blockers"]),
        &mux,
        Opts {
            extra: &[("PATH", &path)],
            stdin: "{}",
            ..Opts::default()
        },
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    assert_eq!(ran.err, "w2: cleanup mark dropped: #860 closed");
    assert_eq!(after["workspaces"]["w2"].get("cleanup"), None);

    Ok(())
}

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
        Opts {
            extra: &[],
            stdin: "{}",
            ..Opts::default()
        },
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
        Opts {
            extra: &[],
            stdin: "{}",
            ..Opts::default()
        },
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
        Opts {
            extra: &[],
            stdin: "{}",
            ..Opts::default()
        },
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

#[test]
fn a_check_wait_icebox_keeps_unsaved_work_and_marks_why() -> Res<()> {
    let world = world("send")?;
    let state_file = world.root.join(".overbridge/state.json");

    std::fs::write(world.root.join("w2/app/scratch.txt"), "unsaved")?;
    let mux = Client::new(System::default(), Options::default());
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "wake-icebox"]),
        &mux,
        Opts {
            extra: &[],
            stdin: r#"{"ws":"w2","next":"carry on"}"#,
            ..Opts::default()
        },
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    assert_eq!(ran.out.trim(), r#"{"ok":true,"value":true}"#, "{}", ran.err);
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"]["reason"],
        "check-wait"
    );

    Ok(())
}

#[test]
fn a_wake_effect_without_its_workspace_answers_the_missing_field() -> Res<()> {
    let world = world("send")?;
    let mux = Client::new(System::default(), Options::default());
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "wake-deliver"]),
        &mux,
        Opts {
            extra: &[],
            stdin: "{}",
            ..Opts::default()
        },
    )?;

    assert_eq!(
        ran.out.trim(),
        r#"{"ok":false,"error":"the effect needs `ws`"}"#
    );

    Ok(())
}
