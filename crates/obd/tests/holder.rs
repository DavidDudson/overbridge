//! A real holder process: the agent it holds is still the same process after the host that started it is replaced.

use std::collections::BTreeMap;
use std::io;
use std::time::{Duration, Instant};

use ob_proc::Procs;
use ob_pty::holder::{Holders, adopt_all};
use ob_pty::{Event, Host, Signal, Size, Spawn};
use obd::holder_run::ProcessLaunch;

const DEADLINE: Duration = Duration::from_secs(20);

fn shown(session: &ob_pty::Session, want: &str) -> bool {
    let attached = session.attach();
    let mut seen = attached.replay;
    let began = Instant::now();
    while !String::from_utf8_lossy(&seen).contains(want) && began.elapsed() < DEADLINE {
        if let Ok(Event::Output(bytes)) = attached.events.recv_timeout(DEADLINE) {
            seen.extend(bytes);
        }
    }

    String::from_utf8_lossy(&seen).contains(want)
}

#[test]
fn the_agent_outlives_the_host_that_started_it() -> io::Result<()> {
    let dir = tempfile::Builder::new().prefix("h").tempdir_in("/tmp")?;
    let launch = ProcessLaunch {
        exe: env!("CARGO_BIN_EXE_obd").into(),
    };
    let first = Host::new(
        Box::new(Holders::new(dir.path(), 4096, Box::new(launch))),
        4096,
    );
    let spec = Spawn {
        argv: vec!["sh".into(), "-c".into(), "echo up; exec cat".into()],
        env: BTreeMap::new(),
        cwd: "/".into(),
    };
    let started = first
        .spawn("agent-w", &spec, Size::default())
        .map_err(io::Error::other)?;
    assert!(shown(&started, "up"), "the agent ran");

    let (id, spawned) = adopt_all(dir.path())
        .pop()
        .ok_or_else(|| io::Error::other("no holder was left"))?;
    let second = Host::new(Box::new(ob_pty::NativePty), 4096);
    let adopted = second.adopt(&id, spawned).map_err(io::Error::other)?;

    assert_eq!((id.as_str(), adopted.pid()), ("agent-w", started.pid()));
    assert!(shown(&adopted, "up"), "its output came back");
    adopted.write(b"again\n").map_err(io::Error::other)?;
    assert!(shown(&adopted, "again"), "it answers the new host");
    adopted.signal(Signal::Kill).map_err(io::Error::other)?;
    assert!(ended(&adopted), "a signal through the holder ends it");

    Ok(())
}

#[test]
fn ending_the_workspace_ends_an_adopted_agent() -> io::Result<()> {
    let dir = tempfile::Builder::new().prefix("h").tempdir_in("/tmp")?;
    let launch = ProcessLaunch {
        exe: env!("CARGO_BIN_EXE_obd").into(),
    };
    let first = Host::new(
        Box::new(Holders::new(dir.path(), 4096, Box::new(launch))),
        4096,
    );
    let spec = Spawn {
        argv: vec!["sh".into(), "-c".into(), "echo up; exec cat".into()],
        env: BTreeMap::new(),
        cwd: "/".into(),
    };
    let started = first
        .spawn("agent-w", &spec, Size::default())
        .map_err(io::Error::other)?;
    assert!(shown(&started, "up"), "the agent ran");
    let (id, spawned) = adopt_all(dir.path())
        .pop()
        .ok_or_else(|| io::Error::other("no holder was left"))?;
    let second = Host::new(Box::new(ob_pty::NativePty), 4096);
    let adopted = second.adopt(&id, spawned).map_err(io::Error::other)?;

    let (dropped, kept) = second.reap_workspace("w");

    assert_eq!((dropped, kept), (vec!["agent-w".to_owned()], Vec::new()));
    assert!(ended(&adopted), "the agent under the holder is gone");

    Ok(())
}

#[test]
fn a_holder_process_that_never_answers_is_killed() -> io::Result<()> {
    let dir = tempfile::Builder::new().prefix("h").tempdir_in("/tmp")?;
    let launch = ProcessLaunch {
        exe: concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/stuck-holder.sh"
        )
        .into(),
    };
    let holders =
        Holders::new(dir.path(), 4096, Box::new(launch)).with_start_wait(Duration::from_secs(2));
    let spec = Spawn {
        argv: vec!["sh".into()],
        env: BTreeMap::new(),
        cwd: "/".into(),
    };

    let started = Host::new(Box::new(holders), 4096).spawn("agent-w", &spec, Size::default());

    assert!(started.is_err(), "{started:?}");
    let pid = std::fs::read_to_string(dir.path().join("pid"))?;
    // gone, or a zombie until its reaper runs
    let pid = pid.trim().parse().map_err(io::Error::other)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let procs = Procs::system();
    let alive = || runtime.block_on(procs.pid_alive(pid));
    let began = Instant::now();
    while alive() && began.elapsed() < DEADLINE {
        std::thread::park_timeout(Duration::from_millis(5));
    }
    assert!(!alive(), "the holder was killed");

    Ok(())
}

fn ended(session: &ob_pty::Session) -> bool {
    let began = Instant::now();
    while session.running() && began.elapsed() < DEADLINE {
        std::thread::park_timeout(Duration::from_millis(5));
    }

    !session.running()
}
