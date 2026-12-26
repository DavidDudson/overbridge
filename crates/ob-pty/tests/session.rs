mod support;

use std::fs;
use std::io::{self, Read, Write as _};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::thread;
use std::time::{Duration, Instant};

use ob_pty::holder::{Holders, Holding, Launch, adopt_all, held, hold};
use ob_pty::{Event, ExitInfo, Host, Session, Signal, Size, error};
use pretty_assertions::assert_eq;

use support::{FakePty, spec};

const CAP: usize = 1024;

fn start(fake: &FakePty) -> Result<Arc<Session>, error::Failure> {
    Session::start(fake, &spec(), Size::default(), CAP)
}

/// A probe client sees the last chunk once it is in the scrollback.
fn settle(session: &Session, fake: &support::Fake) -> Option<()> {
    let probe = session.attach();
    fake.emit(b"\0").ok()?;
    while probe.events.recv().ok()? != Event::Output(b"\0".to_vec()) {}

    Some(())
}

#[test]
fn reattach_replays_the_screen_then_streams() {
    let pty = FakePty::default();
    let session = start(&pty).expect("starts");
    let fake = pty.take();
    fake.emit(b"abc").expect("the pump is running");
    settle(&session, &fake).expect("the pump settles");

    let attached = session.attach();
    assert_eq!(attached.replay, b"abc\0".to_vec(), "screen so far");
    fake.emit(b"def").expect("the pump is running");
    assert_eq!(
        attached.events.recv().expect("event"),
        Event::Output(b"def".to_vec()),
        "live output"
    );
}

#[test]
fn a_wrapped_ring_replays_with_the_modes_the_client_would_have_lost() {
    let pty = FakePty::default();
    let session = start(&pty).expect("starts");
    let fake = pty.take();
    fake.emit(b"\x1b[?2004h\x1b[>5u")
        .expect("the pump is running");
    fake.emit(&vec![b'x'; CAP * 2])
        .expect("the pump is running");
    settle(&session, &fake).expect("the pump settles");

    let replay = session.attach().replay;
    let tail = "\x1b[?1l\x1b[?25h\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1005l\x1b[?1006l\x1b[?1015l\x1b[?1016l\x1b[?2004h\x1b[<32u\x1b[=0;1u\x1b[>5u";
    assert!(
        replay.ends_with(tail.as_bytes()),
        "modes restored after the ring: {:?}",
        String::from_utf8_lossy(
            replay
                .get(replay.len().saturating_sub(200)..)
                .unwrap_or_default()
        )
    );
}

#[test]
fn a_wrapped_ring_enters_the_alternate_screen_only_when_the_replay_no_longer_does() {
    let filler = vec![b'x'; CAP * 2];
    let cases: [(&[u8], &[u8], bool); 5] = [
        (b"\x1b[?1049h", b"", true),
        (b"\x1b[?1049h\x1b[?1049l", b"", false),
        (b"", b"\x1b[?1049h", false),
        (b"\x1b[?1049h", b"\x1b[?1049l$ ", true),
        (b"\x1b[?1049h", b"\x1b[?1049l$ \x1b[?1049h", true),
    ];
    for (before, after, entered) in cases {
        let pty = FakePty::default();
        let session = start(&pty).expect("starts");
        let fake = pty.take();
        // an empty write would read as the end of output
        for bytes in [before, &filler, after]
            .into_iter()
            .filter(|bytes| !bytes.is_empty())
        {
            fake.emit(bytes).expect("the pump is running");
        }
        settle(&session, &fake).expect("the pump settles");

        let replay = session.attach().replay;

        assert_eq!(
            replay.starts_with(b"\x1b[?1049h"),
            entered,
            "{before:?} then {after:?}"
        );
    }
}

#[test]
fn session_survives_every_client_leaving() {
    let pty = FakePty::default();
    let session = start(&pty).expect("starts");
    let fake = pty.take();
    drop(session.attach());
    fake.emit(b"while nobody watched")
        .expect("the pump is running");
    settle(&session, &fake).expect("the pump settles");

    assert!(session.running(), "still running with no client");
    assert_eq!(
        session.attach().replay,
        b"while nobody watched\0".to_vec(),
        "output kept for the next client"
    );
}

#[test]
fn exit_reaches_attached_and_late_clients() {
    let pty = FakePty::default();
    let session = start(&pty).expect("starts");
    let mut fake = pty.take();
    fake.emit(b"bye").expect("the pump is running");
    let live = session.attach();
    fake.finish(3).expect("the pump is running");

    let done = ExitInfo {
        code: Some(3),
        signal: None,
    };
    assert_eq!(
        live.events.iter().last(),
        Some(Event::Exit(done.clone())),
        "attached client"
    );
    let late = session.attach();
    assert_eq!(late.replay, b"bye".to_vec(), "late replay");
    assert_eq!(
        late.events.recv().expect("event"),
        Event::Exit(done),
        "late client sees the exit"
    );
    assert!(
        matches!(session.write(b"x"), Err(error::Failure::Ended)),
        "no input after exit"
    );
}

#[test]
fn input_resize_and_signals_reach_the_child() {
    let pty = FakePty::default();
    let session = start(&pty).expect("starts");
    let fake = pty.take();
    session.write(b"ls\r").expect("write");
    session
        .resize(Size {
            rows: 50,
            cols: 120,
        })
        .expect("resize");
    session.signal(Signal::Term).expect("signal");

    assert_eq!(
        *fake.written.lock().expect("lock"),
        b"ls\r".to_vec(),
        "keystrokes"
    );
    assert_eq!(
        *fake.sizes.lock().expect("lock"),
        vec![Size {
            rows: 50,
            cols: 120
        }],
        "size"
    );
    assert_eq!(
        *fake.signals.lock().expect("lock"),
        vec![Signal::Term],
        "signals"
    );
}

#[test]
fn a_client_that_stops_reading_is_dropped_not_waited_for() {
    let pty = FakePty::default();
    let session = start(&pty).expect("starts");
    let fake = pty.take();
    let slow = session.attach();
    for _ in 0..300 {
        fake.emit(b"x").expect("the pump is running");
    }
    // Wait for the pump to take all 300 chunks: a probe client like `settle`'s would overflow its 256-chunk queue.
    while session.attach().replay.len() < 300 {
        thread::yield_now();
    }

    assert_eq!(
        slow.events.try_iter().count(),
        256,
        "queue held 256 chunks, then the client was cut"
    );
    assert!(session.running(), "the session itself carries on");
}

#[test]
fn host_refuses_a_running_name_and_replaces_an_ended_one() {
    let pty = FakePty::default();
    let host = Host::new(Box::new(pty.clone()), CAP);
    let first = host.spawn("ws1", &spec(), Size::default()).expect("first");
    let mut fake = pty.take();

    assert!(
        matches!(
            host.spawn("ws1", &spec(), Size::default()),
            Err(error::Failure::Exists(_))
        ),
        "running name refused"
    );
    assert!(host.busy(), "a running session keeps the daemon up");

    fake.finish(0).expect("the pump is running");
    first.attach().events.recv().expect("exit");
    assert!(!host.busy(), "nothing runs");
    host.spawn("ws1", &spec(), Size::default())
        .expect("replaced");
    assert_eq!(host.list().len(), 1, "one entry per name");
    assert!(
        matches!(host.get("nope"), Err(error::Failure::Unknown(_))),
        "unknown name"
    );
}

#[test]
fn a_descendant_holding_the_terminal_does_not_keep_the_session_running() {
    let pty = FakePty::default();
    let session = start(&pty).expect("starts");
    let fake = pty.take();
    let live = session.attach();
    fake.exit_leaving_stream_open(7)
        .expect("the pump is running");

    let done = ExitInfo {
        code: Some(7),
        signal: None,
    };
    assert_eq!(
        live.events.recv().expect("event"),
        Event::Exit(done),
        "exit reported with the stream still open"
    );
    assert!(
        !session.running(),
        "ended, so a supervisor may restart it and the host may reuse the name"
    );
}

#[test]
fn ending_a_workspace_kills_its_sessions_and_a_supervisor_cannot_bring_them_back() {
    let pty = FakePty::default();
    let host = Host::new(Box::new(pty.clone()), CAP);
    host.spawn("agent-w1", &spec(), Size::default())
        .expect("starts");
    host.spawn("gui-w1-shell", &spec(), Size::default())
        .expect("starts");
    host.spawn("agent-w10", &spec(), Size::default())
        .expect("starts");
    let (agent, shell, other) = (pty.take(), pty.take(), pty.take());

    let (dropped, kept) = host.reap_workspace("w1");

    assert_eq!(
        (dropped, kept),
        (
            vec!["agent-w1".to_owned(), "gui-w1-shell".to_owned()],
            vec![]
        )
    );
    assert_eq!(
        (
            agent.signals.lock().expect("lock").clone(),
            shell.signals.lock().expect("lock").clone(),
            other.signals.lock().expect("lock").clone(),
        ),
        (vec![Signal::Kill], vec![Signal::Kill], vec![])
    );
    assert!(matches!(
        host.restart("agent-w1", &spec(), Size::default()),
        Err(error::Failure::Unknown(_))
    ));
    host.spawn("agent-w1", &spec(), Size::default())
        .expect("an explicit spawn lifts the retirement");
}

const fn size(rows: u16, cols: u16) -> Size {
    Size { rows, cols }
}

#[test]
fn only_the_controller_drives_the_child_and_a_viewer_is_refused() {
    let pty = FakePty::default();
    let session = start(&pty).expect("starts");
    let fake = pty.take();
    session.claim("gui", false).expect("nobody holds control");

    session
        .write_as("gui", b"mine")
        .expect("the controller types");
    session
        .resize_as("gui", size(30, 90))
        .expect("the controller sizes");
    let typed = session.write_as("tui", b"theirs");
    let sized = session.resize_as("tui", size(5, 5));
    let anonymous = session.write(b"http");

    assert!(matches!(&typed, Err(error::Failure::Controlled(holder)) if holder == "gui"));
    assert!(matches!(sized, Err(error::Failure::Controlled(_))));
    assert!(matches!(anonymous, Err(error::Failure::Controlled(_))));
    assert_eq!(
        *fake.written.lock().expect("lock"),
        b"mine".to_vec(),
        "only the controller's bytes"
    );
    assert_eq!(
        *fake.sizes.lock().expect("lock"),
        vec![size(30, 90)],
        "only the controller's size"
    );
}

#[test]
fn control_changes_hands_only_on_a_release_or_an_explicit_take() {
    let pty = FakePty::default();
    let session = start(&pty).expect("starts");
    let first = session.claim("gui", false).expect("first claim");

    assert!(
        matches!(
            session.claim("tui", false),
            Err(error::Failure::Controlled(_))
        ),
        "no silent steal"
    );
    let again = session
        .claim("gui", false)
        .expect("holding it again is fine");
    session.release("gui", first);
    assert_eq!(
        session.controller().as_deref(),
        Some("gui"),
        "an old stream's release leaves the newer claim"
    );
    let taken = session.claim("tui", true).expect("an explicit take");
    assert_eq!(session.controller().as_deref(), Some("tui"));
    session.release("gui", again);
    assert_eq!(
        session.controller().as_deref(),
        Some("tui"),
        "a non-holder cannot release"
    );
    session.release("tui", taken);
    assert_eq!(session.controller(), None);
    session
        .write(b"x")
        .expect("with nobody in control an unowned write goes through");
}

#[test]
fn attaching_never_resizes_and_two_clients_get_one_reply_to_a_query() {
    let pty = FakePty::default();
    let session = start(&pty).expect("starts");
    let fake = pty.take();
    session.claim("gui", false).expect("claim");
    let first = session.attach();
    let second = session.attach();
    fake.emit(b"\x1b[6n")
        .expect("the child asks where the cursor is");

    // both frontends see the query and both would answer it
    for attached in [&first, &second] {
        assert_eq!(
            attached.events.recv().expect("event"),
            Event::Output(b"\x1b[6n".to_vec())
        );
    }
    session
        .write_as("gui", b"\x1b[1;1R")
        .expect("the controller answers");
    assert!(
        session.write_as("tui", b"\x1b[1;1R").is_err(),
        "the viewer's answer is dropped"
    );

    assert_eq!(
        *fake.written.lock().expect("lock"),
        b"\x1b[1;1R".to_vec(),
        "one reply reached the child"
    );
    assert_eq!(
        *fake.sizes.lock().expect("lock"),
        Vec::<Size>::new(),
        "attaching resized nothing"
    );
}

// a session held by a holder outlives the host that started it

const DEADLINE: Duration = Duration::from_secs(20);

/// Stands in for the process obd would start.
struct OnThread(FakePty);

impl Launch for OnThread {
    fn launch(&self, dir: &Path, stem: &str, size: Size, scrollback: usize) -> io::Result<()> {
        let (pty, dir, stem) = (self.0.clone(), dir.to_path_buf(), stem.to_owned());
        thread::spawn(move || {
            let ran = hold(
                &pty,
                &Holding {
                    dir: &dir,
                    stem: &stem,
                    size,
                    scrollback,
                    linger: DEADLINE,
                },
            );
            assert!(ran.is_ok(), "{ran:?}");
        });

        Ok(())
    }
}

fn until(mut done: impl FnMut() -> bool) -> bool {
    let began = Instant::now();
    while began.elapsed() < DEADLINE {
        if done() {
            return true;
        }
        thread::park_timeout(Duration::from_millis(5));
    }

    false
}

/// Waits for a new client's replay to contain `want`.
fn shown(session: &Session, want: &str) -> bool {
    let attached = session.attach();
    let mut seen = attached.replay;
    while !String::from_utf8_lossy(&seen).contains(want) {
        match attached.events.recv_timeout(DEADLINE) {
            Ok(Event::Output(bytes)) => seen.extend(bytes),
            Ok(Event::Exit(_)) | Err(_) => return false,
        }
    }

    true
}

fn host_over(pty: &FakePty, dir: &Path) -> Host {
    Host::new(
        Box::new(Holders::new(dir, 1024, Box::new(OnThread(pty.clone())))),
        1024,
    )
}

#[test]
fn a_second_host_takes_over_the_child_the_first_started() -> io::Result<()> {
    let dir = tempfile::Builder::new().prefix("h").tempdir_in("/tmp")?;
    let pty = FakePty::default();
    let first = host_over(&pty, dir.path());
    let started = first
        .spawn("agent-w", &spec(), Size::default())
        .map_err(io::Error::other)?;
    let mut fake = pty.take();
    fake.emit(b"before restart").map_err(io::Error::other)?;
    assert!(shown(&started, "before restart"), "the first host sees it");
    assert_eq!(
        (held(dir.path(), "agent-w"), held(dir.path(), "agent-x")),
        (true, false)
    );

    let mut found = adopt_all(dir.path());
    let (id, spawned) = found.pop().ok_or_else(|| io::Error::other("no holder"))?;
    assert_eq!((id.as_str(), found.len()), ("agent-w", 0));
    let second = host_over(&FakePty::default(), dir.path());
    let adopted = second.adopt(&id, spawned).map_err(io::Error::other)?;

    assert_eq!(adopted.pid(), started.pid(), "the same child");
    assert!(shown(&adopted, "before restart"), "the ring comes back");
    adopted.write(b"typed").map_err(io::Error::other)?;
    assert!(
        until(|| {
            fake.written
                .lock()
                .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains("typed"))
        }),
        "input reaches the child"
    );
    adopted.signal(Signal::Kill).map_err(io::Error::other)?;
    assert!(
        until(|| fake
            .signals
            .lock()
            .is_ok_and(|got| got.contains(&Signal::Kill))),
        "a signal reaches the child"
    );
    fake.finish(3).map_err(io::Error::other)?;
    assert!(
        until(|| adopted.exit().is_some_and(|info| info.code == Some(3))),
        "the exit comes through"
    );
    assert!(
        until(|| fs::read_dir(dir.path()).is_ok_and(|mut left| left.next().is_none())),
        "the holder leaves once told"
    );

    Ok(())
}

/// Reads until the output holds `want`; false when the stream ends first.
fn reads(from: &mut dyn Read, want: &str) -> bool {
    let mut seen = Vec::new();
    let mut chunk = [0_u8; 4096];
    while !String::from_utf8_lossy(&seen).contains(want) {
        match from.read(&mut chunk) {
            Ok(0) | Err(_) => return false,
            Ok(count) => seen.extend(chunk.iter().take(count)),
        }
    }

    true
}

#[test]
fn an_owner_dropped_for_falling_behind_redials_the_running_child() -> io::Result<()> {
    let dir = tempfile::Builder::new().prefix("h").tempdir_in("/tmp")?;
    let pty = FakePty::default();
    let host = host_over(&pty, dir.path());
    host.spawn("agent-w", &spec(), Size::default())
        .map_err(io::Error::other)?;
    let mut fake = pty.take();
    let adopt = || {
        adopt_all(dir.path())
            .pop()
            .ok_or_else(|| io::Error::other("no holder"))
    };
    let (_, mut slow) = adopt()?;

    // more than the socket buffer and the holder's queue take while nobody reads
    for _ in 0..2000 {
        fake.emit(&[b'x'; 4096]).map_err(io::Error::other)?;
    }
    fake.emit(b"flood over").map_err(io::Error::other)?;
    // a new owner can fall behind too while the flood lasts, so ask again until one sees the end
    assert!(
        until(|| adopt().is_ok_and(|(_, mut fresh)| reads(&mut fresh.reader, "flood over"))),
        "the holder has it all"
    );

    assert!(
        reads(&mut slow.reader, "flood over"),
        "the slow owner is back"
    );
    slow.writer.write_all(b"typed")?;
    assert!(
        until(|| {
            fake.written
                .lock()
                .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains("typed"))
        }),
        "input follows the new stream"
    );
    fake.finish(0).map_err(io::Error::other)?;

    Ok(())
}

#[test]
fn detaching_clients_ends_their_streams_and_keeps_the_child() -> io::Result<()> {
    let dir = tempfile::Builder::new().prefix("h").tempdir_in("/tmp")?;
    let pty = FakePty::default();
    let host = host_over(&pty, dir.path());
    let started = host
        .spawn("agent-w", &spec(), Size::default())
        .map_err(io::Error::other)?;
    let mut fake = pty.take();
    let attached = started.attach();

    host.detach_all();

    assert_eq!(
        attached.events.recv_timeout(DEADLINE).err(),
        Some(RecvTimeoutError::Disconnected)
    );
    assert!(started.running(), "the child stays");
    fake.finish(0).map_err(io::Error::other)?;

    Ok(())
}

#[test]
fn a_holder_nobody_answers_for_is_cleaned_up() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("gone.id"), "agent-gone")?;
    fs::write(dir.path().join("gone.sock"), "")?;

    assert!(adopt_all(dir.path()).is_empty());
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);

    Ok(())
}
