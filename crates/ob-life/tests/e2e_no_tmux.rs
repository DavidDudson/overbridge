//! A workspace's life with no tmux: each command asks the server for the agent's session instead of a tab.

mod common;
mod exe;
mod fake_obd;

use common::{Opts, Ran, Res, World, drive, drive_with, world};
use fake_obd::FakeObd;
use ob_fs::gui_focus;
use pretty_assertions::assert_eq;
use rstest::rstest;

fn run(world: &World, obd: &FakeObd, words: &[&str]) -> Res<Ran> {
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let no_tmux = world.root.join("no-tmux").to_string_lossy().into_owned();

    drive_with(
        world,
        None,
        &words,
        Opts {
            extra: &[("PATH", no_tmux.as_str())],
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

#[test]
fn with_no_server_it_says_how_to_open_the_tab() -> Res<()> {
    let world = world("add")?;
    let words = ["new".to_owned(), "fresh".to_owned()];

    let ran = drive(&world, None, &words, &[])?;

    assert_eq!(ran.out, "fresh");
    assert!(
        ran.err.ends_with(
            "fresh: the server is disabled, so no agent runs. Unset OVERBRIDGE_NO_SERVER and run `overbridge up`"
        ),
        "{}",
        ran.err
    );

    Ok(())
}

#[test]
fn a_removal_that_fails_on_the_server_starts_the_agent_again() -> Res<()> {
    let world = world("rmfinishlocked")?;
    let obd = FakeObd::serving(&["/agent/ensure/w1", "/session/workspace/w1/reap"])?;

    let ran = run(&world, &obd, &["rm", "w1", "--background-finish"])?;

    let started = obd
        .typed()
        .iter()
        .any(|(path, _body)| path.ends_with("/ensure/w1"));
    assert_eq!((ran.code, started), (1, true), "{}", ran.err);

    Ok(())
}

#[rstest]
#[case::waiting_on_checks(&["pause", "fresh"], "check-result")]
#[case::blocked(&["block", "fresh", "--on", "other"], "next-stack")]
fn a_paused_agent_is_stopped_and_its_inbox_event_starts_it_again(
    #[case] pause: &[&str],
    #[case] category: &str,
) -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&[
        "/agent/ensure/fresh",
        "/agent/ensure/other",
        "/session/workspace/fresh/reap",
    ])?;
    run(&world, &obd, &["new", "fresh"])?;
    run(&world, &obd, &["new", "other", "app"])?;

    let paused = run(&world, &obd, pause)?;
    let reaped = obd
        .typed()
        .iter()
        .any(|(path, _body)| path.ends_with("/reap"));
    assert_eq!((paused.code, reaped), (0, true), "{}", paused.err);

    write_event(&world, category, 0)?;
    let woken = effect(&world, &obd, "inbox-wake", r#"{"ws":"fresh"}"#)?;

    assert_eq!(
        (woken.out.as_str(), restarts(&obd).len()),
        (r#"{"ok":true,"value":true}"#, 1),
        "{}",
        woken.err
    );

    Ok(())
}

#[test]
fn a_workspace_goes_from_creation_to_removal_on_the_server() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/fresh", "/session/workspace/fresh/reap"])?;

    for words in [
        &["new", "fresh"][..],
        &["icebox", "fresh"],
        &["thaw", "fresh"],
        &["rm", "fresh", "--force"],
    ] {
        let ran = run(&world, &obd, words)?;

        assert_eq!(ran.code, 0, "{words:?}: {}", ran.err);
    }

    let asked: Vec<(String, String)> = obd.typed();
    let ensure = |body: &str| ("/agent/ensure/fresh".to_owned(), body.to_owned());
    let reap = ("/session/workspace/fresh/reap".to_owned(), String::new());

    assert_eq!(
        asked[..3],
        [
            ensure(r#"{"prompt":"","resume":false}"#),
            reap,
            ensure(r#"{"prompt":"/read-handoff","resume":true}"#),
        ]
    );

    Ok(())
}

#[test]
fn go_moves_the_open_window_and_says_when_none_is() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/fresh"])?;
    let meta = world.root.join(".overbridge");
    run(&world, &obd, &["new", "fresh"])?;

    let closed = run(&world, &obd, &["go", "fresh"])?;
    gui_focus::show(&meta, None)?;
    let open = run(&world, &obd, &["go", "fresh"])?;

    assert_eq!(
        (closed.code, open.code, open.out.as_str()),
        (1, 0, "→ fresh")
    );
    assert!(closed.err.ends_with("no GUI is open"), "{}", closed.err);
    assert_eq!(
        gui_focus::asked(&meta).map(|ask| ask.ws),
        Some("fresh".to_owned())
    );

    Ok(())
}

fn put(file: &std::path::Path, body: &str) -> Res<()> {
    std::fs::create_dir_all(file.parent().ok_or("a file has a folder")?)?;
    std::fs::write(file, body)?;

    Ok(())
}

fn now_ms() -> Res<u64> {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;

    Ok(u64::try_from(since.as_millis())?)
}

/// What a session was doing when it was killed.
#[derive(Debug, Clone, Copy)]
enum Doing {
    Asking,
    Editing,
    AwaitingChecks,
    Waiting,
    WorkingTasks,
    /// The machine restarted under it: its pid may be anyone's now.
    EditingThroughAReboot,
}

#[rstest]
#[case::open_question(Doing::Asking, "Ask it again with AskUserQuestion")]
#[case::mid_edit(Doing::Editing, "before you run it again:\n- Edit")]
#[case::queued_check(Doing::AwaitingChecks, "- app: just test")]
#[case::wait(Doing::Waiting, "Waits still registered:")]
#[case::tasks(Doing::WorkingTasks, "Tasks still open:\n- 1 write the fix")]
#[case::reboot(Doing::EditingThroughAReboot, "- Edit")]
fn a_killed_session_is_told_what_it_was_doing_and_resumed(
    #[case] doing: Doing,
    #[case] told: &str,
) -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/fresh"])?;
    let meta = world.root.join(".overbridge");
    let agent = meta.join("agent");
    run(&world, &obd, &["new", "fresh", "app"])?;
    let dirty = world.root.join("fresh/app/dirty.txt");
    put(&dirty, "half an edit")?;

    let mut session = std::process::Command::new("sleep").arg("600").spawn()?;
    let rebooted = matches!(doing, Doing::EditingThroughAReboot);
    let boot = if rebooted {
        "an-earlier-boot".to_owned()
    } else {
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    put(
        &agent.join("fresh.owner"),
        &format!("{}\n{boot}", session.id()),
    )?;
    put(&agent.join("fresh.turn.json"), r#"{"startedAt":1}"#)?;
    let call = |tool: &str| format!(r#"{{"agent":"","tool":"{tool}","since":1}}"#);
    match doing {
        Doing::Asking => put(&agent.join("fresh.calls/t1"), &call("AskUserQuestion"))?,
        Doing::Editing | Doing::EditingThroughAReboot => {
            put(&agent.join("fresh.calls/t1"), &call("Edit"))?;
        }
        Doing::AwaitingChecks => {
            let check = ob_checkq::wake::Check {
                repo: "app".to_owned(),
                command: "just test".to_owned(),
                stamp: "s".to_owned(),
                pass_dir: "p".to_owned(),
            };
            assert!(ob_checkq::wake::register(&meta, "fresh", "b1", &check, 1));
        }
        Doing::Waiting => {
            let ran = run(&world, &obd, &["wait", "fresh", "--until", "after:2h"])?;
            assert_eq!(ran.code, 0, "{}", ran.err);
        }
        Doing::WorkingTasks => {
            let file = meta.join("state.json");
            let mut state: serde_json::Value = serde_json::from_slice(&std::fs::read(&file)?)?;
            state["workspaces"]["fresh"]["tasks"] = serde_json::json!([
                {"id": 1, "title": "write the fix", "kind": "impl", "created": "2026-01-01T00:00:00.000Z"}
            ]);
            put(&file, &state.to_string())?;
        }
    }

    let running = effect(&world, &obd, "resume-interrupted", r#"{"ws":"fresh"}"#)?;
    if !rebooted {
        assert_eq!(
            running.out, r#"{"ok":true,"value":false}"#,
            "{}",
            running.err
        );
        session.kill()?;
        session.wait()?;
        let dead = effect(&world, &obd, "resume-interrupted", r#"{"ws":"fresh"}"#)?;
        assert_eq!(dead.out, r#"{"ok":true,"value":true}"#, "{}", dead.err);
    }

    let file = meta.join("inbox/fresh.json");
    let mut inbox: serde_json::Value = serde_json::from_slice(&std::fs::read(&file)?)?;
    let events = inbox["events"]
        .as_array_mut()
        .ok_or("the inbox holds events")?;
    assert_eq!(events.len(), 1);
    let body = events[0]["body"].as_str().unwrap_or_default().to_owned();
    assert!(body.contains(told), "{body}");
    // past the grace a live session gets to take an event
    events[0]["atMs"] = now_ms()?.saturating_sub(120_000).into();
    put(&file, &inbox.to_string())?;

    let woken = effect(&world, &obd, "inbox-wake", r#"{"ws":"fresh"}"#)?;

    assert_eq!(woken.out, r#"{"ok":true,"value":true}"#, "{}", woken.err);
    let started = restarts(&obd);
    assert!(
        started
            .last()
            .is_some_and(|body| body.contains(r#""resume":true"#)),
        "{started:?}"
    );
    assert_eq!(std::fs::read_to_string(&dirty)?, "half an edit");
    if rebooted {
        session.kill()?;
        session.wait()?;
    }

    Ok(())
}

/// `run` for a command obd feeds on stdin.
fn effect(world: &World, obd: &FakeObd, kind: &str, input: &str) -> Res<Ran> {
    let words = ["watch", "effect", kind].map(str::to_owned);
    let no_tmux = world.root.join("no-tmux").to_string_lossy().into_owned();

    drive_with(
        world,
        None,
        &words,
        Opts {
            extra: &[("PATH", no_tmux.as_str())],
            stdin: input,
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

/// Leave one unread event of `category`, `age_ms` old, in the inbox of `fresh`.
fn write_event(world: &World, category: &str, age_ms: u128) -> Res<()> {
    let inbox = world.root.join(".overbridge/inbox");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let at = now.saturating_sub(age_ms);
    std::fs::create_dir_all(&inbox)?;
    std::fs::write(
        inbox.join("fresh.json"),
        format!(
            r#"{{"events":[{{"id":"e1","category":"{category}","priority":1,"atMs":{at},"summary":"s","body":"b"}}]}}"#
        ),
    )?;

    Ok(())
}

/// The bodies sent to start `fresh` after its creation.
fn restarts(obd: &FakeObd) -> Vec<String> {
    obd.typed()
        .into_iter()
        .filter(|(path, _body)| path == "/agent/ensure/fresh")
        .skip(1)
        .map(|(_path, body)| body)
        .collect()
}

#[test]
fn a_watch_delivery_starts_an_ended_agent_on_the_task() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/fresh"])?;
    run(&world, &obd, &["new", "fresh"])?;
    let input = r#"{"entry":{"repo":"app","slug":"o/app","branch":"feat/five","pr":5,"ws":"fresh","since":"2026-01-01T00:00:00.000Z","noticedAt":"2026-01-01T00:00:00.000Z"},"prompt":"fix CI"}"#;

    let ran = effect(&world, &obd, "deliver", input)?;

    assert_eq!(
        (ran.out.as_str(), restarts(&obd)),
        (
            r#"{"ok":true,"value":"reopened fresh's agent"}"#,
            vec![r#"{"prompt":"fix CI","resume":true}"#.to_owned()]
        ),
        "{}",
        ran.err
    );

    Ok(())
}

#[test]
fn an_inbox_event_starts_an_ended_agent() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/fresh"])?;
    run(&world, &obd, &["new", "fresh"])?;
    write_event(&world, "review-feedback", 120_000)?;

    let ran = effect(&world, &obd, "inbox-wake", r#"{"ws":"fresh"}"#)?;

    assert_eq!(
        (ran.out.as_str(), restarts(&obd).len()),
        (r#"{"ok":true,"value":true}"#, 1),
        "{}",
        ran.err
    );

    Ok(())
}

#[test]
fn up_starts_the_orchestration_agents_on_the_server() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/@root"])?;

    let window = world.root.join("fake-gui");
    exe::write(&window, "#!/bin/sh\nexit 0\n")?;
    let window = window.to_string_lossy().into_owned();

    let ran = drive_with(
        &world,
        None,
        &["up".to_owned()],
        Opts {
            extra: &[("OVERBRIDGE_GUI_BIN", window.as_str())],
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )?;

    let asked: Vec<String> = obd.typed().into_iter().map(|(path, _body)| path).collect();
    assert_eq!(asked[..1], ["/agent/ensure/@root"], "{}", ran.err);

    Ok(())
}
