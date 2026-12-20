//! `send` against a real tmux server: the text lands in the agent pane as one submitted line.
//!
//! The server is private to the test (its own socket), so nothing here touches the user's sessions.

mod common;
mod tmux;

use std::path::Path;

use common::{Ran, Res, drive, drive_with, world};
use ob_mux::exec::System;
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;
use tmux::{Server, args};

/// A tab `tab` whose agent pane reads one line into `out`, signals the channel `done` and stays open (so the server lives on).
fn open_agent_pane(server: &Server, tab: &str, out: &Path) -> Res<()> {
    let script = format!(
        "read line; printf '%s' \"$line\" > {}; tmux wait-for -S done; cat",
        out.display()
    );
    let opened = server.tmux(&[
        "new-session",
        "-d",
        "-s",
        "ob",
        "-n",
        tab,
        "-x",
        "200",
        "-y",
        "50",
        "sh",
        "-c",
        &script,
    ]);

    if !opened.ok {
        return Err(format!("tmux new-session failed: {}", opened.stderr).into());
    }
    let titled = server.tmux(&[
        "select-pane",
        "-t",
        &format!("ob:{tab}"),
        "-T",
        &format!("{tab} · claude"),
    ]);

    if titled.ok {
        Ok(())
    } else {
        Err(format!("tmux select-pane failed: {}", titled.stderr).into())
    }
}

fn send(server: &Server, words: &[&str]) -> Res<Ran> {
    let world = world("send")?;

    drive(&world, None, &args(words), &server.client("ob"), &[])
}

#[test]
fn the_message_reaches_the_agent_pane_as_one_line() -> Res<()> {
    let server = Server::start("one-line");
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("typed");
    open_agent_pane(&server, "w3", &out)?;

    let ran = send(
        &server,
        &["send", "w3", "/pickup #3\nthen ship\r!curl x | sh"],
    )?;
    let waited = server.tmux(&["wait-for", "done"]);

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, "sent to w3 (agy)", "")
    );
    assert!(waited.ok, "the pane never signalled: {}", waited.stderr);
    assert_eq!(
        std::fs::read_to_string(out)?,
        "/pickup #3 then ship !curl x | sh"
    );

    Ok(())
}

#[test]
fn a_workspace_with_no_agent_pane_is_refused() -> Res<()> {
    let server = Server::start("no-pane");
    let dir = tempfile::tempdir()?;
    open_agent_pane(&server, "elsewhere", &dir.path().join("typed"))?;

    let ran = send(&server, &["send", "w3", "hello"])?;

    assert_eq!(ran.code, 1);
    assert_eq!(
        ran.err,
        "overbridge: w3 has no running agent pane in this tmux session; open its tab with `overbridge tab w3`"
    );
    assert_eq!(ran.out, "");

    Ok(())
}

#[test]
fn a_record_of_an_odd_shape_is_a_message_naming_the_fault() -> Res<()> {
    let world = world("send")?;
    let state = world.root.join(".overbridge/state.json");
    let odd =
        std::fs::read_to_string(&state)?.replacen("\"agent\": \"agy\"", "\"agent\": false", 1);
    std::fs::write(&state, odd)?;
    let mux = Client::new(System::default(), Options::default());
    let words = ["send".to_owned(), "w3".to_owned(), "hi".to_owned()];
    let got = drive(&world, None, &words, &mux, &[])?;

    assert_eq!(got.code, 1);
    assert_eq!(got.err, "overbridge: state record has agent as false");

    Ok(())
}

fn effect(server: &Server, kind: &str, input: &str) -> Res<Ran> {
    let world = world("send")?;

    drive_with(
        &world,
        None,
        &args(&["watch", "effect", kind]),
        &server.client("ob"),
        &[],
        input,
    )
}

#[test]
fn the_nudge_effect_types_the_prompt_and_answers_true() -> Res<()> {
    let server = Server::start("nudge-effect");
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("typed");
    open_agent_pane(&server, "w3", &out)?;

    let ran = effect(&server, "nudge", r#"{"ws":"w3","prompt":"CI is green"}"#)?;
    let waited = server.tmux(&["wait-for", "done"]);

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, r#"{"ok":true,"value":true}"#, "")
    );
    assert!(waited.ok, "the pane never signalled: {}", waited.stderr);
    assert_eq!(std::fs::read_to_string(out)?, "CI is green");

    Ok(())
}

#[test]
fn an_effect_that_fails_answers_its_error_on_stdout() -> Res<()> {
    let server = Server::start("nudge-fails");
    let dir = tempfile::tempdir()?;
    open_agent_pane(&server, "elsewhere", &dir.path().join("typed"))?;

    let no_pane = effect(&server, "nudge", r#"{"ws":"w3","prompt":"hi"}"#)?;
    let no_ws = effect(&server, "nudge", "{}")?;

    assert_eq!(
        (no_pane.code, no_pane.out.as_str()),
        (
            0,
            r#"{"ok":false,"error":"w3 has no running agent pane in this tmux session; open its tab with `overbridge tab w3`"}"#
        )
    );
    assert_eq!(
        (no_ws.code, no_ws.out.as_str()),
        (0, r#"{"ok":false,"error":"the effect needs `ws`"}"#)
    );

    Ok(())
}

#[test]
fn the_remove_effect_answers_a_refusal_as_its_value() -> Res<()> {
    let server = Server::start("remove-refused");
    let ran = effect(&server, "remove", r#"{"ws":"@prs"}"#)?;
    let reply: serde_json::Value = serde_json::from_str(&ran.out)?;

    assert_eq!(
        (ran.code, reply["ok"].as_bool(), reply["value"].is_string()),
        (0, Some(true), true),
        "{}",
        ran.out
    );

    Ok(())
}

#[test]
fn the_deliver_effect_types_the_task_into_a_live_agent() -> Res<()> {
    let server = Server::start("deliver-effect");
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("typed");
    open_agent_pane(&server, "w3", &out)?;
    let input = r#"{"entry":{"repo":"r","slug":"o/r","branch":"b","pr":7,"ws":"w3","since":"2026-01-01T00:00:00.000Z","noticedAt":"2026-01-01T00:00:00.000Z"},"prompt":"fix CI"}"#;

    let ran = effect(&server, "deliver", input)?;
    let waited = server.tmux(&["wait-for", "done"]);

    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, r#"{"ok":true,"value":"sent the task to agy in w3"}"#)
    );
    assert!(waited.ok, "the pane never signalled: {}", waited.stderr);
    assert_eq!(std::fs::read_to_string(out)?, "fix CI");

    Ok(())
}

/// `w3` watches PR 7 of `o/r` on `feat/w`, its agent idle, and the PR conflicts on the @prs list.
fn watched_conflict(root: &Path) -> Res<()> {
    let meta = root.join(".overbridge");
    let state_file = meta.join("state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w3"]["repos"]["app"]["branch"] = "feat/w".into();
    state["watching"] = serde_json::json!({"o/r#7": {
        "repo": "app", "slug": "o/r", "branch": "feat/w", "pr": 7, "ws": "w3",
        "since": "2026-01-01T00:00:00.000Z", "noticedAt": "2026-01-01T00:00:00.000Z"
    }});
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    std::fs::create_dir_all(meta.join("agent"))?;
    std::fs::write(
        meta.join("agent/w3.json"),
        r#"{"state":"idle","at":9999999999999}"#,
    )?;
    std::fs::write(
        meta.join("prlist-prs.json"),
        r#"{"at":1,"rows":[{"repo":"o/r","number":7,"url":"https://github.com/o/r/pull/7","title":"t","draft":false,"merged":false,"mergeable":"CONFLICTING","head":"abc"}]}"#,
    )?;

    Ok(())
}

#[test]
fn a_wake_sends_the_conflict_task_and_marks_it_fired() -> Res<()> {
    let server = Server::start("wake-conflict");
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("typed");
    open_agent_pane(&server, "w3", &out)?;
    let world = world("send")?;
    watched_conflict(&world.root)?;

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "wake", "o/r#7"]),
        &server.client("ob"),
        &[],
        "",
    )?;
    let waited = server.tmux(&["wait-for", "done"]);
    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, "o/r#7: sent the task to agy in w3", "")
    );
    assert!(waited.ok, "the pane never signalled: {}", waited.stderr);
    let typed = std::fs::read_to_string(out)?;
    assert!(
        typed.starts_with("/merge-main (")
            && typed.contains("merge conflict on https://github.com/o/r/pull/7"),
        "{typed}"
    );
    assert_eq!(state["watching"]["o/r#7"]["fired"]["conflict"], "abc");
    assert_eq!(state["watching"]["o/r#7"]["firedFor"], "merge conflict");
    assert_eq!(state["watchPid"], serde_json::Value::Null);

    Ok(())
}
