use std::error::Error;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ob_terminal::{
    ClientConfig, ExitInfo, Notice, PtydClient, ScreenConfig, Session, SessionError, SpawnRequest,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

type Outcome = Result<(), Box<dyn Error>>;

const WAIT: Duration = Duration::from_secs(5);

struct Script {
    running: bool,
    /// Written after an `attach` reply: (tag, payload).
    frames: Vec<(u8, Vec<u8>)>,
    /// Refuse with this error.
    refuse: Option<&'static str>,
}

struct Daemon {
    socket: PathBuf,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl Daemon {
    fn start(name: &str, script: Script) -> Result<Self, Box<dyn Error>> {
        let socket = std::env::temp_dir().join(format!("obt-{}-{name}.sock", std::process::id()));
        drop(std::fs::remove_file(&socket));
        let listener = UnixListener::bind(&socket)?;
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        let script = Arc::new(script);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let log = Arc::clone(&log);
                let script = Arc::clone(&script);
                thread::spawn(move || drop(serve(stream, &log, &script)));
            }
        });
        Ok(Self { socket, requests })
    }

    fn socket_path(&self) -> &std::path::Path {
        &self.socket
    }

    fn client(&self, config: ClientConfig) -> PtydClient {
        PtydClient::new(&self.socket, config)
    }

    fn ops(&self) -> Result<Vec<String>, Box<dyn Error>> {
        let log = self.requests.lock().map_err(|err| err.to_string())?;
        Ok(log
            .iter()
            .filter_map(|request| request.get("op").and_then(Value::as_str).map(str::to_owned))
            .collect())
    }

    fn requests_of(&self, op: &str) -> Result<Vec<Value>, Box<dyn Error>> {
        let log = self.requests.lock().map_err(|err| err.to_string())?;
        Ok(log
            .iter()
            .filter(|request| request.get("op").and_then(Value::as_str) == Some(op))
            .cloned()
            .collect())
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.socket));
    }
}

fn serve(
    mut stream: UnixStream,
    log: &Mutex<Vec<Value>>,
    script: &Script,
) -> Result<(), Box<dyn Error>> {
    let mut line = String::new();
    BufReader::new(stream.try_clone()?).read_line(&mut line)?;
    let request: Value = serde_json::from_str(&line)?;
    let op = request
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    log.lock().map_err(|err| err.to_string())?.push(request);
    let reply = match (script.refuse, op.as_str()) {
        (Some(message), _) => json!({ "error": message }),
        (None, "list") => {
            let sessions = if script.running {
                json!([{ "id": "agent", "pid": 7, "running": true, "exit": null }])
            } else {
                json!([])
            };
            json!({ "ok": true, "sessions": sessions })
        }
        (None, "spawn") => json!({ "ok": true, "id": "agent", "pid": 7 }),
        (None, _) => json!({ "ok": true }),
    };
    stream.write_all(format!("{reply}\n").as_bytes())?;
    if op == "attach" && script.refuse.is_none() {
        for (tag, payload) in &script.frames {
            let length = u32::try_from(payload.len())?;
            let mut framed = vec![*tag];
            framed.extend_from_slice(&length.to_be_bytes());
            framed.extend_from_slice(payload);
            stream.write_all(&framed)?;
        }
    }
    Ok(())
}

fn spawn_request() -> SpawnRequest {
    SpawnRequest {
        argv: vec!["claude".to_owned()],
        env: [("TERM".to_owned(), "xterm-256color".to_owned())].into(),
        cwd: PathBuf::from("/work"),
        columns: 20,
        rows: 3,
    }
}

fn output(text: &str) -> (u8, Vec<u8>) {
    (0, text.as_bytes().to_vec())
}

fn open(daemon: &Daemon) -> Result<Session, SessionError> {
    Session::open(
        daemon.client(ClientConfig::default()),
        "agent",
        &spawn_request(),
        ScreenConfig::default(),
    )
}

fn pump_all(session: &mut Session) -> Result<(Vec<Notice>, Option<ExitInfo>), SessionError> {
    let mut notices = Vec::new();
    loop {
        match session.pump(WAIT) {
            Ok(pumped) => {
                notices.extend(pumped.notices);
                if pumped.exit.is_some() {
                    return Ok((notices, pumped.exit));
                }
            }
            Err(SessionError::Closed) => return Ok((notices, None)),
            Err(err) => return Err(err),
        }
    }
}

fn row_text(session: &Session, row: usize) -> String {
    session
        .screen()
        .snapshot()
        .lines
        .get(row)
        .map_or_default(|runs| runs.iter().map(|run| run.text.as_str()).collect())
}

#[test]
fn a_missing_session_is_started_attached_and_resized_in_that_order() -> Outcome {
    let daemon = Daemon::start(
        "spawn",
        Script {
            running: false,
            frames: vec![output("hi")],
            refuse: None,
        },
    )?;

    let mut session = open(&daemon)?;
    let pumped = session.pump(WAIT)?;

    assert_eq!(daemon.ops()?, ["list", "spawn", "attach", "resize"]);
    assert_eq!(
        daemon.requests_of("spawn")?,
        [json!({
            "op": "spawn", "id": "agent", "argv": ["claude"], "env": { "TERM": "xterm-256color" },
            "cwd": "/work", "rows": 3, "cols": 20
        })]
    );
    assert_eq!(
        (pumped.changed, row_text(&session, 0)),
        (true, "hi".to_owned())
    );
    Ok(())
}

#[test]
fn a_running_session_is_attached_without_a_spawn_and_its_replay_fills_the_screen() -> Outcome {
    let daemon = Daemon::start(
        "reattach",
        Script {
            running: true,
            frames: vec![output("one\r\ntwo")],
            refuse: None,
        },
    )?;

    let mut session = open(&daemon)?;
    pump_all(&mut session)?;

    assert_eq!(daemon.ops()?, ["list", "attach", "resize"]);
    assert_eq!(
        (row_text(&session, 0), row_text(&session, 1)),
        ("one".to_owned(), "two".to_owned())
    );
    Ok(())
}

#[test]
fn attach_joins_a_running_session_and_never_starts_one() -> Outcome {
    let running = Daemon::start(
        "attach-up",
        Script {
            running: true,
            frames: vec![output("one")],
            refuse: None,
        },
    )?;
    let absent = Daemon::start(
        "attach-down",
        Script {
            running: false,
            frames: Vec::new(),
            refuse: None,
        },
    )?;

    let mut session = Session::attach(
        running.client(ClientConfig::default()),
        "agent",
        (80, 24),
        ScreenConfig::default(),
    )?;
    pump_all(&mut session)?;
    let refused = Session::attach(
        absent.client(ClientConfig::default()),
        "agent",
        (80, 24),
        ScreenConfig::default(),
    )
    .map(|_| ());

    assert_eq!(running.ops()?, ["list", "attach", "resize"]);
    assert_eq!(row_text(&session, 0), "one");
    assert_eq!(
        refused.map_err(|error| error.to_string()),
        Err("ptyd refused: no session agent is running".to_owned())
    );
    assert_eq!(absent.ops()?, ["list"]);
    Ok(())
}

#[test]
fn a_running_session_is_told_a_row_short_so_the_first_resize_redraws_it() -> Outcome {
    let daemon = Daemon::start(
        "nudge",
        Script {
            running: true,
            frames: vec![output("one")],
            refuse: None,
        },
    )?;

    let mut session = Session::attach(
        daemon.client(ClientConfig::default()),
        "agent",
        (80, 24),
        ScreenConfig::default(),
    )?;
    session.resize(80, 24)?;

    let sizes: Vec<_> = daemon
        .requests_of("resize")?
        .iter()
        .map(|request| (request["cols"].clone(), request["rows"].clone()))
        .collect();
    assert_eq!(sizes, [(json!(80), json!(23)), (json!(80), json!(24))]);
    assert_eq!(session.screen().snapshot().rows, 24);
    Ok(())
}

#[test]
fn a_query_in_the_replay_is_answered_only_for_a_session_just_started() -> Outcome {
    let query = || vec![output("\x1b[5n")];
    let fresh = Daemon::start(
        "fresh",
        Script {
            running: false,
            frames: query(),
            refuse: None,
        },
    )?;
    let reattached = Daemon::start(
        "again",
        Script {
            running: true,
            frames: query(),
            refuse: None,
        },
    )?;

    open(&fresh)?.pump(WAIT)?;
    open(&reattached)?.pump(WAIT)?;

    assert_eq!(
        fresh.requests_of("input")?,
        [json!({ "op": "input", "id": "agent", "bytes": [27, 91, 48, 110] })]
    );
    assert_eq!(reattached.requests_of("input")?.len(), 0);
    Ok(())
}

#[test]
fn a_replay_keeps_the_title_but_not_old_clipboard_writes_or_colour_queries() -> Outcome {
    let daemon = Daemon::start(
        "stale",
        Script {
            running: true,
            frames: vec![output("\x1b]52;c;aGk=\x07\x1b]11;?\x07\x07\x1b]0;kept\x07")],
            refuse: None,
        },
    )?;

    let mut session = open(&daemon)?;
    let (notices, _) = pump_all(&mut session)?;

    assert_eq!(notices, [Notice::Title("kept".to_owned())]);
    assert_eq!(daemon.requests_of("input")?.len(), 0);
    Ok(())
}

#[test]
fn live_output_after_the_replay_is_always_answered_and_other_notices_reach_the_host() -> Outcome {
    let frames = vec![output("old"), output("\x1b[5n\x1b]0;title\x07")];
    let daemon = Daemon::start(
        "live",
        Script {
            running: true,
            frames,
            refuse: None,
        },
    )?;

    let mut session = open(&daemon)?;
    let (notices, _) = pump_all(&mut session)?;

    assert_eq!(notices, [Notice::Title("title".to_owned())]);
    assert_eq!(daemon.requests_of("input")?.len(), 1);
    Ok(())
}

#[test]
fn an_exit_frame_ends_the_session_with_its_code() -> Outcome {
    let exit = (1, br#"{"code":3,"signal":null}"#.to_vec());
    let daemon = Daemon::start(
        "exit",
        Script {
            running: true,
            frames: vec![output("bye"), exit],
            refuse: None,
        },
    )?;

    let mut session = open(&daemon)?;
    let (_, seen) = pump_all(&mut session)?;

    assert_eq!(
        seen,
        Some(ExitInfo {
            code: Some(3),
            signal: None
        })
    );
    Ok(())
}

#[test]
fn a_refusal_from_the_daemon_is_an_error_with_its_message() -> Outcome {
    let daemon = Daemon::start(
        "refuse",
        Script {
            running: false,
            frames: vec![],
            refuse: Some("no such session"),
        },
    )?;

    let error = open(&daemon).err().map(|err| err.to_string());

    assert_eq!(error.as_deref(), Some("ptyd refused: no such session"));
    Ok(())
}

#[test]
fn a_replay_over_the_frame_limit_is_refused_not_buffered() -> Outcome {
    let daemon = Daemon::start(
        "limit",
        Script {
            running: true,
            frames: vec![output("0123456789")],
            refuse: None,
        },
    )?;
    let config = ClientConfig {
        max_frame_bytes: 4,
        ..ClientConfig::default()
    };

    let mut session = Session::open(
        daemon.client(config),
        "agent",
        &spawn_request(),
        ScreenConfig::default(),
    )?;
    let error = session.pump(WAIT).err().map(|err| err.to_string());

    assert_eq!(
        error.as_deref(),
        Some("attach stream: frame of 10 bytes is over the 4 byte limit")
    );
    Ok(())
}

#[test]
fn input_that_is_not_text_goes_as_bytes_in_requests_the_daemon_accepts() -> Outcome {
    let daemon = Daemon::start(
        "input",
        Script {
            running: true,
            frames: vec![],
            refuse: None,
        },
    )?;
    let session = open(&daemon)?;
    let payload: Vec<u8> = [27, 91, 77, 200, 255]
        .iter()
        .copied()
        .cycle()
        .take(40_000)
        .collect();

    session.write(&payload)?;

    let requests = daemon.requests_of("input")?;
    let lengths: Vec<usize> = requests
        .iter()
        .map(|request| {
            request
                .get("bytes")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        })
        .collect();
    assert_eq!(lengths, [16_384, 16_384, 7_232]);
    assert_eq!(
        requests
            .first()
            .and_then(|request| request.get("bytes"))
            .and_then(Value::as_array)
            .map(|bytes| bytes.iter().take(5).cloned().collect::<Vec<_>>()),
        Some(vec![
            json!(27),
            json!(91),
            json!(77),
            json!(200),
            json!(255)
        ])
    );
    Ok(())
}

#[test]
fn a_resize_to_the_same_size_sends_nothing() -> Outcome {
    let daemon = Daemon::start(
        "resize",
        Script {
            running: false,
            frames: vec![],
            refuse: None,
        },
    )?;
    let mut session = open(&daemon)?;

    session.resize(20, 3)?;
    session.resize(40, 10)?;

    assert_eq!(
        daemon.requests_of("resize")?,
        [
            json!({ "op": "resize", "id": "agent", "rows": 3, "cols": 20 }),
            json!({ "op": "resize", "id": "agent", "rows": 10, "cols": 40 }),
        ]
    );
    assert_eq!(session.screen().snapshot().columns, 40);
    Ok(())
}

#[test]
fn an_inline_redraw_replayed_after_a_reattach_matches_the_screen_before() -> Outcome {
    let redraw = "\r\n> draft\r\n  ready\x1b[1A\x1b[2K\x1b[1G> final\x1b[1B\x1b[2K\x1b[1G  done";
    let live = Daemon::start(
        "inline-a",
        Script {
            running: false,
            frames: vec![output(redraw)],
            refuse: None,
        },
    )?;
    let replayed = Daemon::start(
        "inline-b",
        Script {
            running: true,
            frames: vec![output(redraw)],
            refuse: None,
        },
    )?;

    let mut first = open(&live)?;
    pump_all(&mut first)?;
    let mut second = open(&replayed)?;
    pump_all(&mut second)?;

    assert_eq!(first.screen().snapshot(), second.screen().snapshot());
    assert_eq!(
        (row_text(&second, 1), row_text(&second, 2)),
        ("> final".to_owned(), "  done".to_owned())
    );
    Ok(())
}

#[test]
fn a_resize_the_daemon_refuses_is_not_remembered() -> Outcome {
    let daemon = Daemon::start(
        "rr",
        Script {
            running: true,
            frames: vec![],
            refuse: None,
        },
    )?;
    let mut session = open(&daemon)?;
    drop(std::fs::remove_file(daemon.socket_path()));

    let refused = session.resize(40, 10);

    assert_eq!(
        (refused.is_err(), session.screen().snapshot().columns),
        (true, 20)
    );
    Ok(())
}
