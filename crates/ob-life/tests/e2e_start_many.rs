//! `start --many` with a fake `overbridge` as the children over a real fixture root: scheduling, config
//! section, timeout and half-made workspace cleanup run for real.

mod common;
mod exe;
mod tmux;

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixListener;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{Opts, Ran, Res, World, drive, drive_with, world};
use ob_life::SocketApi;
use pretty_assertions::assert_eq;
use serde_json::Value;
use tmux::{Server, args};

/// The child program.
///
/// `start <repo> <id>` notes how many are running, takes `TAKES` seconds and prints `gh-app-<id>` (item 5 makes
/// its workspace, then hangs when `hang` exists); `rm <name>` drops it from `state.json`.
fn fake_self(world: &World) -> Res<String> {
    let root = world.root.to_string_lossy().into_owned();
    let path = world.root.join("fake-ob");
    let script = format!(
        r#"#!/bin/sh
root="{root}"
state="$root/.overbridge/state.json"
case "$1" in
  start)
    id="$3"
    echo "$id" >> "$root/started.log"
    if [ -e "$root/hang" ]; then
      jq --arg name "$(cat "$root/hang")" '.workspaces[$name] = {{created: "2026-01-07T00:00:00.000Z", topic: "item:app:5", repos: {{}}}}' "$state" > "$state.tmp" && mv "$state.tmp" "$state"
      exec sleep 30
    fi
    mkdir -p "$root/running"
    : > "$root/running/$id"
    ls "$root/running" | wc -l >> "$root/peak.log"
    sleep 0.3
    rm "$root/running/$id"
    echo "gh-app-$id" ;;
  rm)
    jq --arg name "$2" 'del(.workspaces[$name])' "$state" > "$state.tmp" && mv "$state.tmp" "$state"
    echo "removed $2" >&2 ;;
esac
"#
    );

    exe::write(&path, script)?;

    Ok(path.to_string_lossy().into_owned())
}

const CALM: &str = r#"{"pressure":{"level":0}}"#;

fn obd_saying(view: &'static str) -> Res<SocketApi> {
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let sock = std::path::PathBuf::from(format!(
        "/tmp/ob-many-{}-{}.sock",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    drop(std::fs::remove_file(&sock));
    let listener = UnixListener::bind(&sock)?;

    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();

            while reader.read_line(&mut line).is_ok_and(|read| read > 0)
                && !line.ends_with("\r\n\r\n")
            {}
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{view}",
                view.len()
            );
            drop(reader.get_mut().write_all(reply.as_bytes()));
        }
    });

    Ok(SocketApi::new(sock, Vec::new()))
}

fn many(world: &World, server: &Server, config: Option<&str>, words: &[&str]) -> Res<Ran> {
    many_under(world, server, Some(&obd_saying(CALM)?), config, words)
}

fn many_under(
    world: &World,
    server: &Server,
    obd: Option<&SocketApi>,
    config: Option<&str>,
    words: &[&str],
) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let own = fake_self(world)?;
    let path = format!("{root}/bin:{}", std::env::var("PATH").unwrap_or_default());
    let home = format!("{root}/home");
    let mut all = vec!["start", "app"];

    all.extend_from_slice(words);
    all.extend(["--many", "--stagger-seconds", "0"]);

    if let Some(text) = config {
        std::fs::write(world.root.join("config.yml"), text)?;
    }

    let extra = [
        ("HOME", home.as_str()),
        ("OVERBRIDGE_SELF", own.as_str()),
        ("PATH", path.as_str()),
    ];
    let words = args(&all);
    let mux = server.client("ob");

    let Some(obd) = obd else {
        return drive(world, None, &words, &mux, &extra);
    };

    drive_with(
        world,
        None,
        &words,
        &mux,
        Opts {
            extra: &extra,
            obd: Some(obd),
            ..Opts::default()
        },
    )
}

/// The most children that ran at once, as the fake program counted them.
fn peak(world: &World) -> Res<usize> {
    let log = std::fs::read_to_string(world.root.join("peak.log"))?;

    Ok(log
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .max()
        .unwrap_or(0))
}

fn workspaces(world: &World) -> Res<Vec<String>> {
    let state: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    Ok(state
        .get("workspaces")
        .and_then(Value::as_object)
        .map_or_else(Vec::new, |held| held.keys().cloned().collect()))
}

#[test]
fn jobs_runs_that_many_children_at_once() -> Res<()> {
    let server = Server::start("many-jobs");
    let world = world("start")?;

    let ran = many(&world, &server, None, &["5", "6", "7", "8", "--jobs", "2"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(
        ran.out,
        "5   started gh-app-5\n6   started gh-app-6\n7   started gh-app-7\n8   started gh-app-8\n4 started, 0 failed, 0 skipped"
    );
    assert_eq!(peak(&world)?, 2);

    Ok(())
}

#[test]
fn without_a_server_the_children_run_one_at_a_time() -> Res<()> {
    let server = Server::start("many-unknown");
    let world = world("start")?;

    let ran = many_under(&world, &server, None, None, &["5", "6", "--jobs", "2"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(peak(&world)?, 1);

    Ok(())
}

#[test]
fn the_configured_max_jobs_caps_the_default() -> Res<()> {
    let server = Server::start("many-config");
    let world = world("start")?;

    let ran = many(
        &world,
        &server,
        Some("life:\n  start-many:\n    max-jobs: 1\n"),
        &["5", "6", "7"],
    )?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(peak(&world)?, 1);

    Ok(())
}

#[test]
fn a_stopped_machine_starts_no_child_and_skips_every_item() -> Res<()> {
    let server = Server::start("many-pressure");
    let world = world("start")?;

    let obd = obd_saying(r#"{"pressure":{"level":2,"hot":3,"asleep":[]}}"#)?;
    let ran = many_under(
        &world,
        &server,
        Some(&obd),
        None,
        &["5", "6", "--wait-seconds", "0"],
    )?;

    assert_eq!(ran.code, 1);
    assert_eq!(
        ran.out,
        "5   skipped: machine under pressure. Not started\n6   skipped: machine under pressure. Not started\n0 started, 0 failed, 2 skipped"
    );
    assert!(!world.root.join("started.log").exists());

    Ok(())
}

#[rstest::rstest]
#[case::plain_name("many-timeout", "gh-app-5")]
#[case::suffixed_name("many-suffix", "gh-app-5-2")]
fn a_child_past_the_timeout_is_killed_and_its_half_made_workspace_removed(
    #[case] socket: &str,
    #[case] made: &str,
) -> Res<()> {
    let server = Server::start(socket);
    let world = world("start")?;

    std::fs::write(world.root.join("hang"), made)?;
    let ran = many(
        &world,
        &server,
        Some("life:\n  start-many:\n    child-timeout: 1s\n"),
        &["5"],
    )?;

    assert_eq!(ran.code, 1);
    assert_eq!(
        ran.out,
        format!(
            "5   failed: start did not finish in 1s (removed half-made {made})\n0 started, 1 failed, 0 skipped"
        )
    );
    assert!(ran.err.contains(&format!("removed {made}")), "{}", ran.err);
    assert!(!workspaces(&world)?.contains(&made.to_owned()));

    Ok(())
}
