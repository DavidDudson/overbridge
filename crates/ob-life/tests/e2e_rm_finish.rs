//! `begin_removal` and the `rm --background-finish` worker on real tmux and git worktrees.
//!
//! Begin marks the workspace, starts the worker and closes the tab; the worker removes and logs, or restores
//! and reopens the tab.

mod common;
mod exe;
mod tmux;

use std::cell::RefCell;

use common::{Ran, Res, World, drive, world};
use ob_fs::{Pace as _, SystemPace};
use ob_life::{Begin, BeginIo, Landing, RemoveError, begin_removal, worker_spawner};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::Value;
use tmux::{Server, args};

fn session(server: &Server, tabs: &[&str]) -> Res<()> {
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

    if !made.ok {
        return Err(format!("tmux could not start: {}", made.stderr).into());
    }

    for tab in tabs {
        let opened = server.tmux(&["new-window", "-d", "-t", "ob", "-n", tab, "cat"]);

        assert!(opened.ok, "{}", opened.stderr);
    }

    Ok(())
}

fn windows(server: &Server) -> Vec<String> {
    server
        .tmux(&["list-windows", "-t", "ob", "-F", "#{window_name}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect()
}

fn state(world: &World) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?)
}

fn env(world: &World) -> ob_cli::Env {
    ob_cli::Env {
        root: world.root.clone(),
        cwd: world.root.clone(),
        name: None,
    }
}

/// Long-running stub for reopened panes' `OVERBRIDGE_SELF`. Named by path: a detached client's panes get its `PATH`,
/// and an exiting pane takes its window before the test lists it.
fn stub_own_command(world: &World) -> Res<()> {
    let bin = world.root.join("bin");

    std::fs::create_dir_all(&bin)?;

    let script = bin.join("ob");

    exe::write(&script, "#!/bin/sh\nexec cat\n")?;

    Ok(())
}

/// Begin the removal of `ws` with a spawner that only records it, so the test runs the worker itself once the tab is closed.
fn begin(
    server: &Server,
    world: &World,
    ws: &str,
    cause: Option<&str>,
) -> (Result<(), RemoveError>, Vec<String>) {
    let client = server.client("ob");
    let spawned = RefCell::new(Vec::new());
    let spawn = |name: &str| {
        spawned.borrow_mut().push(name.to_owned());

        // a live pid, as a running worker has: a mark whose pid is dead no longer counts as removing
        Ok(std::process::id())
    };
    let io = BeginIo {
        now_ms: 1_900_000_000_000,
        mux: &client,
        spawn: &spawn,
        top: &|_| None,
    };
    let done = begin_removal(
        &env(world),
        ws,
        &Begin {
            previous: None,
            landing: Landing::Always,
            cause,
        },
        &io,
    );

    (done, spawned.into_inner())
}

fn worker(server: &Server, world: &World, ws: &str) -> Res<Ran> {
    let root = world.root.display().to_string();
    let home = format!("{root}/home");
    let cache = format!("{root}/cache");
    let path = format!("{root}/bin:{}", std::env::var("PATH").unwrap_or_default());
    let own = format!("{root}/bin/ob");

    drive(
        world,
        None,
        &args(&["rm", ws, "--background-finish"]),
        &server.client("ob"),
        &[
            ("HOME", home.as_str()),
            ("XDG_CACHE_HOME", cache.as_str()),
            ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
            ("PATH", path.as_str()),
            ("OVERBRIDGE_SELF", own.as_str()),
        ],
    )
}

/// What a cleanup log record says: the workspace, how it ended, what removed it and the stage it had reached.
fn first_record(after: &Value) -> [String; 4] {
    ["ws", "outcome", "cause", "stage"].map(|key| {
        after
            .get("cleanups")
            .and_then(|log| log.get(0))
            .and_then(|record| record.get(key))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    })
}

fn some(text: &str) -> String {
    text.to_owned()
}

#[test]
fn begin_marks_spawns_and_closes_the_tab_then_the_worker_removes_and_logs() -> Res<()> {
    let server = Server::start("rmf-all");
    session(&server, &["w1", "w2"])?;
    let world = world("rmfinishclean")?;

    let (done, spawned) = begin(&server, &world, "w1", None);
    let mark = state(&world)?["workspaces"]["w1"]["removing"].clone();

    assert_eq!(
        (done, spawned, mark["pid"].clone(), mark["cause"].clone()),
        (
            Ok(()),
            vec!["w1".to_owned()],
            Value::from(std::process::id()),
            Value::from("cleanup")
        )
    );
    assert_eq!(
        (windows(&server), world.root.join("w1").exists()),
        (vec!["@root".to_owned(), "w2".to_owned()], true),
        "the tab closed and the user landed elsewhere, and nothing is removed before the worker runs"
    );

    let got = worker(&server, &world, "w1")?;
    let after = state(&world)?;

    assert_eq!((got.code, got.out.as_str()), (0, ""), "{}", got.err);
    assert_eq!(
        (
            world.root.join("w1").exists(),
            after["workspaces"].get("w1").is_some()
        ),
        (false, false),
        "the folder and the state entry are gone"
    );
    assert_eq!(
        first_record(&after),
        [some("w1"), some("removed"), some("cleanup"), some("ci")]
    );
    let record: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/outcomes/w1.json"),
    )?)?;

    assert_eq!(record["end"]["cause"], "cleanup");

    Ok(())
}

#[test]
fn a_direct_removal_writes_the_ending_too() -> Res<()> {
    let server = Server::start("rmf-direct");
    session(&server, &["w1"])?;
    let world = world("rmfinishclean")?;
    let home = world.root.join("home").display().to_string();

    let got = drive(
        &world,
        None,
        &args(&["rm", "w1", "--force"]),
        &server.client("ob"),
        &[("HOME", home.as_str())],
    )?;
    let record: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/outcomes/w1.json"),
    )?)?;

    assert_eq!(
        (got.code, record["end"]["cause"].as_str()),
        (0, Some("kill")),
        "{}",
        got.err
    );

    Ok(())
}

#[test]
fn begin_refuses_unsaved_work_unless_it_is_a_kill_and_a_second_begin_is_refused() -> Res<()> {
    let server = Server::start("rmf-refuse");
    session(&server, &["w1"])?;
    let world = world("rmdirty")?;
    let failed = |text: &str| Err(RemoveError::Failed(text.to_owned()));

    let refused = begin(&server, &world, "w1", None);

    assert_eq!(
        refused,
        (
            failed("w1 has uncommitted changes or unpushed commits. Not removing"),
            vec![]
        )
    );
    assert_eq!(windows(&server), ["@root", "w1"]);

    let killed = begin(&server, &world, "w1", Some("kill"));

    assert_eq!(killed, (Ok(()), vec!["w1".to_owned()]));
    assert_eq!(
        state(&world)?["workspaces"]["w1"]["removing"]["cause"],
        "kill"
    );
    assert_eq!(
        begin(&server, &world, "w1", Some("kill")),
        (failed("w1 is already being removed"), vec![])
    );

    Ok(())
}

#[test]
fn a_failed_worker_restores_the_workspace_with_the_error_and_reopens_its_tab() -> Res<()> {
    let server = Server::start("rmf-fail");
    session(&server, &["w1"])?;
    let world = world("rmfinishlocked")?;
    stub_own_command(&world)?;

    let (done, _spawned) = begin(&server, &world, "w1", None);

    assert_eq!((done, windows(&server)), (Ok(()), vec!["@root".to_owned()]));

    let got = worker(&server, &world, "w1")?;
    let after = state(&world)?;
    let card = &after["workspaces"]["w1"];
    let error = card["removeError"].as_str().unwrap_or_default();

    assert_eq!(got.code, 1);
    assert!(
        got.err.contains("removing the app worktree failed"),
        "{}",
        got.err
    );
    assert_eq!(
        (
            card.get("removing").is_some(),
            card["removeFailures"].clone(),
            error.contains("worktree")
        ),
        (false, Value::from(1), true),
        "{card}"
    );
    assert_eq!(
        (
            first_record(&after)[1].clone(),
            world.root.join("w1/app").exists(),
            windows(&server)
        ),
        (
            some("failed"),
            true,
            vec!["@root".to_owned(), "w1".to_owned()]
        ),
        "nothing was removed and the tab is back"
    );

    Ok(())
}

#[test]
fn the_worker_spawner_runs_the_command_detached_with_its_output_in_the_remove_log() -> Res<()> {
    let world = world("rmfinishclean")?;
    let script = world.root.join("fake-ob.sh");

    exe::write(&script, "#!/bin/sh\necho \"$@ $PWD\"\n")?;
    let env = env(&world);
    let spawn = worker_spawner(&env, vec![script.display().to_string(), "lead".to_owned()]);
    let pid = spawn("w1").map_err(|why| why.to_string())?;
    let log = world.root.join(".overbridge/remove/w1.log");

    // the worker is detached, so the only thing to wait on is its output
    for _attempt in 0..400 {
        if std::fs::read_to_string(&log).is_ok_and(|text| text.contains("--background-finish")) {
            break;
        }
        SystemPace.pause(std::time::Duration::from_millis(25));
    }
    let missing = worker_spawner(&env, vec!["/no/such/ob".to_owned()])("w2");

    assert_eq!(
        (
            pid > 0,
            std::fs::read_to_string(&log)?.trim().to_owned(),
            missing.is_err()
        ),
        (
            true,
            format!("lead rm w1 --background-finish {}", world.root.display()),
            true
        )
    );

    Ok(())
}

#[test]
fn begin_refuses_an_invalid_life_config_before_marking_or_closing_anything() -> Res<()> {
    let server = Server::start("rmf-badcfg");
    session(&server, &["w1"])?;
    let world = world("rm")?;
    let file = world.root.join("config.yml");
    let mut config = std::fs::read_to_string(&file).unwrap_or_default();

    config.push_str("\nlife:\n  remove:\n    git-timeouts: 1s\n");
    std::fs::write(&file, config)?;

    let (done, spawned) = begin(&server, &world, "w1", Some("kill"));

    assert!(
        matches!(&done, Err(RemoveError::Failed(text)) if text.contains("Nothing was removed")),
        "{done:?}"
    );
    assert_eq!(spawned, Vec::<String>::new());
    assert_eq!(windows(&server), ["@root", "w1"]);
    assert_eq!(state(&world)?["workspaces"]["w1"].get("removing"), None);

    Ok(())
}

/// What is in the way of `w1` of `rmfinishstale` (`feat/x`, clean, no PR) once it holds a cleanup mark.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Marked {
    Clean,
    Dirty,
    AtAnotherCommit,
    Admin,
    Proposals,
}

fn mark(world: &World, case: Marked) -> Res<()> {
    let head = std::process::Command::new("git")
        .arg("-C")
        .arg(world.root.join("w1/app"))
        .args(["rev-parse", "HEAD"])
        .output()?;
    let head = if case == Marked::AtAnotherCommit {
        "f".repeat(40)
    } else {
        String::from_utf8(head.stdout)?.trim().to_owned()
    };
    let mut marked = state(world)?;
    let record = marked
        .pointer_mut("/workspaces/w1")
        .and_then(Value::as_object_mut)
        .ok_or("w1 record")?;

    record.insert(
        "cleanup".to_owned(),
        serde_json::json!({"reason": "filed", "at": "x", "heads": {"app": head}}),
    );

    if case == Marked::Admin {
        record.insert("admin".to_owned(), serde_json::json!({"since": "x"}));
    }
    std::fs::write(
        world.root.join(".overbridge/state.json"),
        marked.to_string(),
    )?;

    if case == Marked::Proposals {
        std::fs::create_dir_all(world.root.join(".overbridge/propose"))?;
        std::fs::write(
            world.root.join(".overbridge/propose/w1.json"),
            serde_json::json!({"v": 1, "nextId": 2, "proposals": [{
                "id": 1, "rev": 1, "dir": "/x", "file": "a", "kind": "comments",
                "why": "w", "diff": "d", "applied": false, "status": "pending"
            }]})
            .to_string(),
        )?;
    }

    if case == Marked::Dirty {
        std::fs::write(world.root.join("w1/app/dirty.txt"), "hi")?;
    }

    Ok(())
}

#[rstest]
#[case::clean("rmf-mark", Marked::Clean, "")]
#[case::unsaved(
    "rmf-mark-dirty",
    Marked::Dirty,
    "w1 is no longer clean (uncommitted or unpushed work); not removed"
)]
#[case::stale(
    "rmf-mark-stale",
    Marked::AtAnotherCommit,
    "w1 is not finished (no merged or open PR, no live cleanup mark, and not a task branch without commits); not removed"
)]
#[case::admin(
    "rmf-mark-admin",
    Marked::Admin,
    "w1 is an orchestration, admin or review workspace, or has proposals waiting on you; not removed"
)]
#[case::proposals(
    "rmf-mark-props",
    Marked::Proposals,
    "w1 is an orchestration, admin or review workspace, or has proposals waiting on you; not removed"
)]
fn a_cleanup_mark_finishes_a_workspace_with_nothing_unsaved(
    #[case] socket: &str,
    #[case] case: Marked,
    #[case] refusal: &str,
) -> Res<()> {
    let server = Server::start(socket);
    session(&server, &["w2"])?;
    let world = world("rmfinishstale")?;
    stub_own_command(&world)?;
    mark(&world, case)?;

    worker(&server, &world, "w1")?;
    let after = state(&world)?;
    let error = after
        .pointer("/workspaces/w1/removeError")
        .and_then(Value::as_str)
        .unwrap_or_default();

    assert_eq!(
        (world.root.join("w1/app").exists(), error),
        (!refusal.is_empty(), refusal)
    );

    Ok(())
}
