//! `tab` against a fixture root and a stand-in server: it starts a workspace's agent, or finds the one running.

#[expect(dead_code, reason = "this binary runs every command with options")]
mod common;
mod fake_obd;

use std::io::{BufReader, Read as _, Write as _};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;

use common::{Opts, Ran, Res, World, drive_with, world};
use fake_obd::FakeObd;
use ob_life::SocketApi;
use pretty_assertions::assert_eq;

fn tab(api: &SocketApi, world: &World, words: &[&str]) -> Res<Ran> {
    let mut all = vec!["tab".to_owned()];
    all.extend(words.iter().map(|word| (*word).to_owned()));

    drive_with(
        world,
        None,
        &all,
        Opts {
            obd: Some(api),
            ..Opts::default()
        },
    )
}

/// The content length the header lines of a request carry; reading stops at the blank line.
fn content_length(reader: &mut impl std::io::BufRead) -> usize {
    let mut line = String::new();
    let mut length = 0_usize;

    while reader.read_line(&mut line).unwrap_or(0) > 0 && !line.trim().is_empty() {
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
        line.clear();
    }

    length
}

/// A server that answers every call by saying the session already runs.
fn running_obd() -> Res<SocketApi> {
    let sock = PathBuf::from(format!("/tmp/ob-tab-{}.sock", std::process::id()));
    drop(std::fs::remove_file(&sock));
    let listener = UnixListener::bind(&sock)?;

    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut body = vec![0_u8; content_length(&mut reader)];
            drop(reader.read_exact(&mut body));
            let said = r#"{"started":false}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{said}",
                said.len()
            );
            drop(reader.get_mut().write_all(reply.as_bytes()));
        }
    });

    Ok(SocketApi::new(sock, Vec::new()))
}

#[test]
fn a_workspace_without_an_agent_gets_one_on_the_prompt() -> Res<()> {
    let obd = FakeObd::serving(&["/agent/ensure/w1"])?;
    let world = world("go")?;

    let ran = tab(&obd.api, &world, &["w1", "--prompt", "do the thing"])?;

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, "", "w1: its agent runs on the server")
    );
    assert_eq!(
        obd.typed(),
        [(
            "/agent/ensure/w1".to_owned(),
            r#"{"prompt":"do the thing","resume":false}"#.to_owned()
        )]
    );

    Ok(())
}

#[test]
fn a_workspace_whose_agent_runs_is_not_sent_the_prompt() -> Res<()> {
    let api = running_obd()?;
    let world = world("go")?;

    let ran = tab(&api, &world, &["w1", "--prompt", "again"])?;

    assert_eq!(
        (ran.code, ran.err.as_str()),
        (0, "w1 already runs its agent. Prompt not sent")
    );

    Ok(())
}

#[test]
fn unknown_removed_and_unnamed_workspaces_say_why_and_open_nothing() -> Res<()> {
    let obd = FakeObd::serving(&["/agent/ensure/w2"])?;
    let world = world("go")?;
    let file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    state["workspaces"]["w2"]["removing"] =
        serde_json::json!({"since": "2026-01-01T00:00:00.000Z", "pid": std::process::id()});
    std::fs::write(&file, serde_json::to_string(&state)?)?;

    let unknown = tab(&obd.api, &world, &["nope"])?;
    let removing = tab(&obd.api, &world, &["w2"])?;
    let none = tab(&obd.api, &world, &[])?;

    assert_eq!(
        (unknown.code, unknown.err.as_str()),
        (1, "overbridge: no workspace 'nope'")
    );
    assert_eq!(
        (removing.code, removing.err.as_str()),
        (
            1,
            "overbridge: w2 is being removed, so it gets no tab. Once it is gone its claims are free"
        )
    );
    assert_eq!(
        (none.code, none.err.as_str()),
        (
            1,
            "overbridge: usage: overbridge tab <name> [--prompt text]"
        )
    );
    assert_eq!(obd.typed(), []);

    Ok(())
}
