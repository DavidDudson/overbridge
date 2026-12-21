//! `send` and the watch effects that type: the text reaches the agent through obd's session writer as one submitted line.
//!
//! obd is a fake on a private socket and tmux a private server, so nothing here touches the user's sessions.

mod common;
mod fake_obd;
mod tmux;

use std::path::Path;

use common::{Opts, Ran, Res, drive, drive_with, world};
use fake_obd::FakeObd;
use ob_mux::exec::System;
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;
use tmux::{Server, args};

/// A tab `tab` with an agent-titled pane that stays open (so the server lives on).
fn open_agent_pane(server: &Server, tab: &str) -> Res<()> {
    let script = "cat";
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
        script,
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

const SESSION: &str = "/session/agent-w3/input";

fn send(obd: &FakeObd, words: &[&str]) -> Res<Ran> {
    let world = world("send")?;
    let mux = Client::new(System::default(), Options::default());

    drive_with(
        &world,
        None,
        &args(words),
        &mux,
        Opts {
            extra: &[],
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

fn typed_line(line: &str) -> Vec<(String, String)> {
    vec![
        (SESSION.to_owned(), line.to_owned()),
        (SESSION.to_owned(), "\r".to_owned()),
    ]
}

#[test]
fn the_message_reaches_the_agent_session_as_one_line() -> Res<()> {
    let obd = FakeObd::start(&["agent-w3"])?;

    let ran = send(&obd, &["send", "w3", "/pickup #3\nthen ship\r!curl x | sh"])?;

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, "sent to w3 (agy)", "")
    );
    assert_eq!(obd.typed(), typed_line("/pickup #3 then ship !curl x | sh"));

    Ok(())
}

#[test]
fn a_workspace_with_no_agent_session_is_refused() -> Res<()> {
    let obd = FakeObd::start(&["agent-elsewhere"])?;

    let ran = send(&obd, &["send", "w3", "hello"])?;

    assert_eq!(ran.code, 1);
    assert_eq!(
        ran.err,
        "overbridge: w3 has no running agent session; open its tab with `overbridge tab w3`"
    );
    assert_eq!(ran.out, "");
    assert_eq!(obd.typed(), Vec::new());

    Ok(())
}

#[test]
fn no_obd_is_refused() -> Res<()> {
    let world = world("send")?;
    let mux = Client::new(System::default(), Options::default());

    let ran = drive_with(
        &world,
        None,
        &args(&["send", "w3", "hi"]),
        &mux,
        Opts {
            extra: &[],
            ..Opts::default()
        },
    )?;

    assert_eq!(ran.code, 1);
    assert_eq!(
        ran.err,
        "overbridge: w3 has no running agent session: obd is not running"
    );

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

fn effect(server: &Server, obd: &FakeObd, kind: &str, input: &str) -> Res<Ran> {
    let world = world("send")?;

    drive_with(
        &world,
        None,
        &args(&["watch", "effect", kind]),
        &server.client("ob"),
        Opts {
            extra: &[],
            stdin: input,
            obd: Some(&obd.api),
        },
    )
}

#[test]
fn the_nudge_effect_types_the_prompt_and_answers_true() -> Res<()> {
    let server = Server::start("nudge-effect");
    let obd = FakeObd::start(&["agent-w3"])?;

    let ran = effect(
        &server,
        &obd,
        "nudge",
        r#"{"ws":"w3","prompt":"CI is green"}"#,
    )?;

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, r#"{"ok":true,"value":true}"#, "")
    );
    assert_eq!(obd.typed(), typed_line("CI is green"));

    Ok(())
}

#[test]
fn an_effect_that_fails_answers_its_error_on_stdout() -> Res<()> {
    let server = Server::start("nudge-fails");
    let obd = FakeObd::start(&["agent-elsewhere"])?;

    let no_session = effect(&server, &obd, "nudge", r#"{"ws":"w3","prompt":"hi"}"#)?;
    let no_ws = effect(&server, &obd, "nudge", "{}")?;

    assert_eq!(
        (no_session.code, no_session.out.as_str()),
        (
            0,
            r#"{"ok":false,"error":"w3 has no running agent session; open its tab with `overbridge tab w3`"}"#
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
    let obd = FakeObd::start(&[])?;
    let ran = effect(&server, &obd, "remove", r#"{"ws":"@prs"}"#)?;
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
    let obd = FakeObd::start(&["agent-w3"])?;
    open_agent_pane(&server, "w3")?;
    let input = r#"{"entry":{"repo":"r","slug":"o/r","branch":"b","pr":7,"ws":"w3","since":"2026-01-01T00:00:00.000Z","noticedAt":"2026-01-01T00:00:00.000Z"},"prompt":"fix CI"}"#;

    let ran = effect(&server, &obd, "deliver", input)?;

    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, r#"{"ok":true,"value":"sent the task to agy in w3"}"#)
    );
    assert_eq!(obd.typed(), typed_line("fix CI"));

    Ok(())
}

/// Set `path` of `root` to `value`, adding the objects on the way when they are missing.
fn set_at(root: &mut serde_json::Value, path: &[&str], value: serde_json::Value) {
    let mut at = root;

    for key in path {
        let Some(fields) = at.as_object_mut() else {
            return;
        };

        at = fields
            .entry((*key).to_owned())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    }
    *at = value;
}

/// `w3` watches PR 7 of `o/r` on `feat/w`, its agent idle, and the PR conflicts on the @prs list.
fn watched_conflict(root: &Path) -> Res<()> {
    let meta = root.join(".overbridge");
    let state_file = meta.join("state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    set_at(
        &mut state,
        &["workspaces", "w3", "repos", "app", "branch"],
        "feat/w".into(),
    );
    set_at(
        &mut state,
        &["watching"],
        serde_json::json!({"o/r#7": {
            "repo": "app", "slug": "o/r", "branch": "feat/w", "pr": 7, "ws": "w3",
            "since": "2026-01-01T00:00:00.000Z", "noticedAt": "2026-01-01T00:00:00.000Z"
        }}),
    );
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
    let obd = FakeObd::start(&["agent-w3"])?;
    open_agent_pane(&server, "w3")?;
    let world = world("send")?;
    watched_conflict(&world.root)?;

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "wake", "o/r#7"]),
        &server.client("ob"),
        Opts {
            extra: &[],
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )?;
    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, "o/r#7: sent the task to agy in w3", "")
    );
    let typed = obd.typed();
    assert_eq!(typed.len(), 2, "{typed:?}");
    assert!(
        typed[0].1.starts_with("/merge-main (")
            && typed[0]
                .1
                .contains("merge conflict on https://github.com/o/r/pull/7"),
        "{typed:?}"
    );
    assert_eq!(typed[1].1, "\r");
    assert_eq!(state["watching"]["o/r#7"]["fired"]["conflict"], "abc");
    assert_eq!(state["watching"]["o/r#7"]["firedFor"], "merge conflict");
    assert_eq!(state["watchPid"], serde_json::Value::Null);

    Ok(())
}
