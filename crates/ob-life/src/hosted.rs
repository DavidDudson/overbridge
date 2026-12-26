//! The client of obd's agent session host (`/session/*`, `crates/obd/src/session_route.rs`).
//!
//! The pane asks obd to start the workspace's supervised agent and shows its output until the session ends; the agent outlives this client.
//! Calls go through [`SessionApi`] and the terminal through [`Terminal`] for fakes; [`crate::hosted_net::SocketApi`] is the real transport. The
//! caller reads the keyboard and its signals (`forward_input`, `resize`, `terminate`). Tests replay `tests/golden/session-host.json`.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use ob_launch::{EXTRA_MARKER as MARKER, split_marker};
use ob_pty::frame::{Frame, FrameDecoder};
use serde_json::{Value, json};

use crate::agent_invocation::{AgentInvocation, InvocationError, Vars};

/// How long `await_restart` waits between two looks at the session list.
pub const POLL: Duration = Duration::from_millis(250);

/// What the host's 409 on a spawn says when the session is already up (`session_route.rs`).
const ALREADY_RUNNING: &str = "already running";
const READ_CHUNK: usize = 8192;

/// One answer of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: String,
}

/// The calls of the host. `None` is any failure to reach it.
pub trait SessionApi {
    /// One request with its whole answer.
    fn call(&self, method: &str, path: &str, body: Option<&[u8]>) -> Option<Reply>;
    /// The body of `GET /session/<ws>/attach`, read as it arrives; `None` unless the host answers 200.
    fn attach(&self, ws: &str) -> Option<Box<dyn Read>>;
    /// Whether session `id` runs in a holder, whether or not the host answers.
    fn held(&self, _id: &str) -> bool {
        false
    }
    /// Start the host again if it does not run.
    fn revive(&self) {}
}

/// The size of the terminal the agent is shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermSize {
    pub rows: u16,
    pub cols: u16,
}

/// The terminal the session is shown in.
pub trait Terminal {
    fn size(&self) -> TermSize;
    fn write(&mut self, bytes: &[u8]);
    /// The session is up and its output follows: take over the keyboard and watch for the terminal changing or closing.
    fn attached(&mut self) {}
    /// Whether the terminal is closing, so nothing should be waited for.
    fn closed(&self) -> bool {
        false
    }
}

/// What to host. `invoke` builds the agent's invocation for the arguments it is given.
pub struct Hosted<'host> {
    pub ws: &'host str,
    pub meta: &'host Path,
    /// The first start's arguments, already resolved for resuming.
    pub extra: &'host [String],
    pub invoke: &'host dyn Fn(&[String]) -> Result<AgentInvocation, InvocationError>,
    /// The caller's environment, which the invocation's adds to.
    pub env: &'host Vars,
}

impl std::fmt::Debug for Hosted<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Hosted")
            .field("ws", &self.ws)
            .field("meta", &self.meta)
            .field("extra", &self.extra)
            .finish_non_exhaustive()
    }
}

/// Whether the host is asked at all: always, unless the server is disabled with `OVERBRIDGE_NO_SERVER`.
#[must_use]
pub fn enabled(var: &dyn Fn(&str) -> Option<String>) -> bool {
    var("OVERBRIDGE_NO_SERVER").is_none_or(|value| value.is_empty())
}

/// The exit code of an exit frame's `{code, signal}`; 1 for a signal or text that is not that.
fn exit_code_of(payload: &[u8]) -> i32 {
    serde_json::from_slice::<Value>(payload)
        .ok()
        .and_then(|exit| exit.get("code")?.as_i64())
        .and_then(|code| i32::try_from(code).ok())
        .unwrap_or(1)
}

/// Write what the session printed to `term` until the stream ends; the exit code when it said how the agent ended.
fn pump(mut stream: Box<dyn Read>, term: &mut dyn Terminal) -> Option<i32> {
    let mut decoder = FrameDecoder::default();
    let mut code = None;
    let mut chunk = [0_u8; READ_CHUNK];
    loop {
        let read = match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return code,
            Ok(count) => count,
        };
        let Ok(frames) = decoder.push(chunk.get(..read).unwrap_or_default()) else {
            return code;
        };
        for frame in frames {
            match frame {
                Frame::Output(bytes) => term.write(&bytes),
                Frame::Exit(payload) => code = Some(exit_code_of(&payload)),
            }
        }
    }
}

/// What `GET /session` says about one session.
enum Listing {
    Down,
    Row { running: bool, supervised: bool },
    Absent,
}

/// Look the workspace's session up in the host's list.
fn listed(api: &dyn SessionApi, ws: &str) -> Listing {
    let Some(reply) = api.call("GET", "/session", None) else {
        return Listing::Down;
    };
    if reply.status != 200 {
        return Listing::Down;
    }
    let Ok(body) = serde_json::from_str::<Value>(&reply.body) else {
        return Listing::Down;
    };
    let row = body
        .get("sessions")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|item| item.get("id").and_then(Value::as_str) == Some(ws))
        });
    let flag = |item: &Value, key: &str| item.get(key).and_then(Value::as_bool) == Some(true);

    row.map_or(Listing::Absent, |item| Listing::Row {
        running: flag(item, "running"),
        supervised: flag(item, "supervised"),
    })
}

/// What asking the host to start the agent came to.
enum Spawn {
    /// It runs: started now or already running.
    Up,
    /// No host answered.
    Silent,
    /// It cannot be hosted, and why.
    Refused(String),
}

/// Ask the host to start the agent.
fn spawn_hosted(
    api: &dyn SessionApi,
    hosted: &Hosted<'_>,
    term: &dyn Terminal,
) -> Result<Spawn, InvocationError> {
    let probe = (hosted.invoke)(&[MARKER.to_owned()])?;
    let Some((head, tail)) = split_marker(&probe.cmd) else {
        return Ok(Spawn::Refused(
            "the launch command hides the agent's arguments".to_owned(),
        ));
    };
    let invocation = (hosted.invoke)(hosted.extra)?;
    let mut env = hosted.env.clone();
    env.extend(invocation.env);
    let launch_env = invocation.launch_env;
    let size = term.size();
    let body = json!({
        "id": ob_pty::agent_id(hosted.ws),
        "cwd": invocation.cwd.to_string_lossy(),
        "env": env,
        "rows": size.rows,
        "cols": size.cols,
        "supervise": {
            "ws": hosted.ws,
            "meta": hosted.meta.to_string_lossy(),
            "head": head,
            "extra": hosted.extra,
            "tail": tail,
            "launchEnv": launch_env,
        },
    });
    let started = api.call("POST", "/session/spawn", Some(body.to_string().as_bytes()));

    Ok(match started {
        None => Spawn::Silent,
        Some(reply)
            if reply.status == 200
                || (reply.status == 409 && reply.body.contains(ALREADY_RUNNING)) =>
        {
            Spawn::Up
        }
        Some(reply) => Spawn::Refused(format!("{} {}", reply.status, reply.body.trim())),
    })
}

/// Start the host again if it is gone, then pause before the next look.
fn revive_and_wait(api: &dyn SessionApi, wait: &dyn Fn()) {
    api.revive();
    wait();
}

/// How asking the host for the agent ended.
enum Claimed {
    Hosted,
    /// Nothing runs the agent yet: the caller supervises it itself.
    Unhosted,
    /// It runs in a holder but cannot be shown.
    Unreachable,
}

/// Ask the host for the agent. While a holder runs it and no host answers, revive the host and wait: it is never started twice.
fn claim(
    api: &dyn SessionApi,
    hosted: &Hosted<'_>,
    term: &mut dyn Terminal,
    wait: &dyn Fn(),
) -> Result<Claimed, InvocationError> {
    let id = ob_pty::agent_id(hosted.ws);
    let mut told = false;
    loop {
        match spawn_hosted(api, hosted, term)? {
            Spawn::Up => return Ok(Claimed::Hosted),
            _ if !api.held(&id) => return Ok(Claimed::Unhosted),
            Spawn::Refused(why) => {
                let line = format!(
                    "overbridge: this agent still runs, but the server refused to attach it: {why}\r\n"
                );
                term.write(line.as_bytes());

                return Ok(Claimed::Unreachable);
            }
            Spawn::Silent => {}
        }
        if !told {
            told = true;
            term.write(b"overbridge: this agent still runs. Waiting for the server (overbridge server start)\r\n");
        }
        // building the launch writes workspace files, so ask again only once something answers
        loop {
            revive_and_wait(api, wait);
            if term.closed() {
                return Ok(Claimed::Unreachable);
            }
            if !api.held(&id) || api.call("GET", "/session", None).is_some() {
                break;
            }
        }
    }
}

/// After the agent exits: wait until the supervisor runs it again (true) or the session is over (false).
fn await_restart(api: &dyn SessionApi, ws: &str, wait: &dyn Fn()) -> bool {
    loop {
        wait();
        match listed(api, ws) {
            Listing::Down => return false,
            // the supervisor may have started it again already; attaching to a running session is always right
            Listing::Row { running: true, .. } => return true,
            Listing::Row {
                supervised: true, ..
            } => {}
            Listing::Row { .. } | Listing::Absent => {
                let _reaped = api.call("POST", &format!("/session/{ws}/reap"), None);

                return false;
            }
        }
    }
}

/// The host is away while session `id` still runs in its holder: it will be taken over again.
fn host_away(api: &dyn SessionApi, id: &str, term: &dyn Terminal) -> bool {
    !term.closed() && api.held(id) && matches!(listed(api, id), Listing::Down)
}

/// Attach and pump output until the session ends for good; the last exit code.
fn attach_loop(api: &dyn SessionApi, ws: &str, term: &mut dyn Terminal, wait: &dyn Fn()) -> i32 {
    let mut last = 1;
    loop {
        let Some(stream) = api.attach(ws) else {
            if host_away(api, ws, term) {
                revive_and_wait(api, wait);

                continue;
            }

            return last;
        };
        let Some(code) = pump(stream, term) else {
            // the stream dropped without an exit: reattach while the session still runs
            match listed(api, ws) {
                Listing::Row { running: true, .. } => wait(),
                Listing::Down if !term.closed() && api.held(ws) => revive_and_wait(api, wait),
                Listing::Down | Listing::Row { .. } | Listing::Absent => return last,
            }

            continue;
        };
        last = code;
        // the supervisor starts it again after a delay, or the session stays down
        if !await_restart(api, ws, wait) {
            return last;
        }
    }
}

/// Runs the workspace's agent in obd's session host and shows it in `term` until it ends for good.
///
/// Returns its exit code, or `None` when obd does not host sessions (not running, older build, server off): the caller then supervises it.
/// An agent already in a holder is never started again: the call revives the host and waits for it. `wait` pauses [`POLL`] between looks.
///
/// # Errors
///
/// The invocation could not be built.
pub fn run_hosted(
    var: &dyn Fn(&str) -> Option<String>,
    api: &dyn SessionApi,
    hosted: &Hosted<'_>,
    term: &mut dyn Terminal,
    wait: &dyn Fn(),
) -> Result<Option<i32>, InvocationError> {
    if !enabled(var) {
        return Ok(None);
    }
    match claim(api, hosted, term, wait)? {
        Claimed::Unhosted => return Ok(None),
        Claimed::Unreachable => return Ok(Some(1)),
        Claimed::Hosted => {}
    }
    term.attached();
    let id = ob_pty::agent_id(hosted.ws);

    Ok(Some(attach_loop(api, &id, term, wait)))
}

/// Shows session `id` in `term` when the host or a holder already runs it.
///
/// Returns its exit code once it ends for good, or `None` when nothing runs it.
pub(crate) fn join_running(
    api: &dyn SessionApi,
    id: &str,
    term: &mut dyn Terminal,
    wait: &dyn Fn(),
) -> Option<i32> {
    let listed = session_running(api, id);
    if listed != Some(true) && !api.held(id) {
        return None;
    }
    term.attached();
    if listed.is_none() {
        term.write(b"overbridge: this agent still runs. Waiting for the server (overbridge server start)\r\n");
        // a size sent to a server that is away is lost
        while !term.closed() && api.held(id) && session_running(api, id).is_none() {
            revive_and_wait(api, wait);
        }
    }
    // the session may have been started without a size, and a signal only says it changed
    resize_session(api, id, term.size());

    Some(attach_loop(api, id, term, wait))
}

/// Type `bytes` into the session: the keystrokes of the caller's terminal.
pub fn forward_input(api: &dyn SessionApi, ws: &str, bytes: &[u8]) -> bool {
    input_session(api, &ob_pty::agent_id(ws), bytes)
}

/// Type `bytes` into session `id`.
pub(crate) fn input_session(api: &dyn SessionApi, id: &str, bytes: &[u8]) -> bool {
    api.call("POST", &format!("/session/{id}/input"), Some(bytes))
        .is_some()
}

/// Tell the session its terminal changed size.
pub fn resize(api: &dyn SessionApi, ws: &str, size: TermSize) -> bool {
    resize_session(api, &ob_pty::agent_id(ws), size)
}

/// Tell session `id` its terminal changed size.
pub(crate) fn resize_session(api: &dyn SessionApi, id: &str, size: TermSize) -> bool {
    // Rows first.
    let body = format!(r#"{{"rows":{},"cols":{}}}"#, size.rows, size.cols);

    api.call(
        "POST",
        &format!("/session/{id}/resize"),
        Some(body.as_bytes()),
    )
    .is_some()
}

/// Ask the agent to stop (SIGTERM): the pane is closing. The caller exits with 128 plus the signal that closed it.
pub fn terminate(api: &dyn SessionApi, ws: &str) -> bool {
    terminate_session(api, &ob_pty::agent_id(ws))
}

/// Ask session `id` to stop (SIGTERM).
pub(crate) fn terminate_session(api: &dyn SessionApi, id: &str) -> bool {
    api.call(
        "POST",
        &format!("/session/{id}/signal"),
        Some(br#"{"signal":"term"}"#),
    )
    .is_some()
}

/// Whether session `id` runs in the host: `None` when the host cannot be asked.
#[must_use]
pub fn session_running(api: &dyn SessionApi, id: &str) -> Option<bool> {
    match listed(api, id) {
        Listing::Down => None,
        Listing::Row { running, .. } => Some(running),
        Listing::Absent => Some(false),
    }
}

/// Runs spawn body `body` as host session `id` (attaching if already running), shown in `term`: its exit code, or `None` if the host refuses.
pub(crate) fn host_pane(
    api: &dyn SessionApi,
    id: &str,
    body: &Value,
    term: &mut dyn Terminal,
    wait: &dyn Fn(),
) -> Option<i32> {
    let started = api.call("POST", "/session/spawn", Some(body.to_string().as_bytes()));
    let up = started.is_some_and(|reply| {
        reply.status == 200 || (reply.status == 409 && reply.body.contains(ALREADY_RUNNING))
    });

    if !up {
        return None;
    }
    term.attached();

    Some(attach_loop(api, id, term, wait))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::fmt::Write as _;
    use std::io::Cursor;
    use std::path::PathBuf;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const GOLDEN: &str = include_str!("../tests/golden/session-host.json");

    fn unhex(text: &str) -> Vec<u8> {
        text.as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().fold(String::new(), |mut out, byte| {
            write!(out, "{byte:02x}").unwrap();
            out
        })
    }

    fn frame(tag: u8, payload: &str) -> Vec<u8> {
        let mut out = vec![tag];
        out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_be_bytes());
        out.extend_from_slice(payload.as_bytes());
        out
    }

    #[test]
    fn frames_parse_as_the_typescript_does() {
        let golden: Value = serde_json::from_str(GOLDEN).unwrap();
        for case in golden["frames"].as_array().unwrap() {
            let input = unhex(case["input"].as_str().unwrap());
            let (frames, used) = ob_pty::frame::parse(&input);
            let got: Vec<Value> = frames
                .iter()
                .map(|item| json!({ "tag": item.tag, "payload": hex(item.payload) }))
                .collect();

            assert_eq!(Value::Array(got), case["frames"], "{}", case["name"]);
            assert_eq!(hex(&input[used..]), case["rest"], "{}", case["name"]);
        }
    }

    #[test]
    fn the_marker_splits_an_argv_as_the_typescript_does() {
        let golden: Value = serde_json::from_str(GOLDEN).unwrap();
        assert_eq!(golden["marker"], MARKER);
        for case in golden["splits"].as_array().unwrap() {
            let argv: Vec<String> = serde_json::from_value(case["argv"].clone()).unwrap();
            let got = split_marker(&argv).map_or(
                Value::Null,
                |(head, tail)| json!({ "head": head, "tail": tail }),
            );

            assert_eq!(got, case["split"], "{}", case["name"]);
        }
    }

    #[rstest]
    #[case::exit_code(br#"{"code":3,"signal":null}"#, 3)]
    #[case::zero(br#"{"code":0,"signal":null}"#, 0)]
    #[case::signalled(br#"{"code":null,"signal":"SIGTERM"}"#, 1)]
    #[case::not_json(b"x", 1)]
    fn an_exit_frame_says_the_code(#[case] payload: &[u8], #[case] want: i32) {
        assert_eq!(exit_code_of(payload), want);
    }

    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<(String, String, String)>>,
        replies: RefCell<VecDeque<Option<Reply>>>,
        streams: RefCell<VecDeque<Vec<u8>>>,
    }

    impl Fake {
        fn reply(self, status: u16, body: &str) -> Self {
            self.replies.borrow_mut().push_back(Some(Reply {
                status,
                body: body.to_owned(),
            }));
            self
        }

        fn stream(self, bytes: Vec<u8>) -> Self {
            self.streams.borrow_mut().push_back(bytes);
            self
        }

        fn paths(&self) -> Vec<String> {
            self.calls
                .borrow()
                .iter()
                .map(|(method, path, _)| format!("{method} {path}"))
                .collect()
        }
    }

    impl SessionApi for Fake {
        fn call(&self, method: &str, path: &str, body: Option<&[u8]>) -> Option<Reply> {
            self.calls.borrow_mut().push((
                method.to_owned(),
                path.to_owned(),
                String::from_utf8_lossy(body.unwrap_or_default()).into_owned(),
            ));
            self.replies.borrow_mut().pop_front().flatten()
        }

        fn attach(&self, _ws: &str) -> Option<Box<dyn Read>> {
            self.streams
                .borrow_mut()
                .pop_front()
                .map(|bytes| -> Box<dyn Read> { Box::new(Cursor::new(bytes)) })
        }
    }

    #[derive(Default)]
    struct Screen {
        out: Vec<u8>,
    }

    impl Terminal for Screen {
        fn size(&self) -> TermSize {
            TermSize {
                rows: 30,
                cols: 100,
            }
        }

        fn write(&mut self, bytes: &[u8]) {
            self.out.extend_from_slice(bytes);
        }
    }

    fn host_enabled_env(_name: &str) -> Option<String> {
        None
    }

    fn run(fake: &Fake, wrapped: bool) -> (Option<i32>, String) {
        let meta = PathBuf::from("/m");
        let env: Vars = [
            ("HOME".to_owned(), "/h".to_owned()),
            ("A".to_owned(), "old".to_owned()),
        ]
        .into();
        let extra = vec!["--continue".to_owned()];
        let invoke = move |args: &[String]| -> Result<AgentInvocation, InvocationError> {
            let cmd = if wrapped {
                vec![
                    "sh".to_owned(),
                    "-c".to_owned(),
                    format!("claude {}", args.join(" ")),
                ]
            } else {
                std::iter::once("claude".to_owned())
                    .chain(args.iter().cloned())
                    .chain(["--name".to_owned(), "w".to_owned()])
                    .collect()
            };
            Ok(AgentInvocation {
                cmd,
                cwd: PathBuf::from("/work"),
                env: [("A".to_owned(), "new".to_owned())].into(),
                launch_env: vec!["A".to_owned()],
            })
        };
        let hosted = Hosted {
            ws: "w",
            meta: &meta,
            extra: &extra,
            invoke: &invoke,
            env: &env,
        };
        let mut screen = Screen::default();
        let code = run_hosted(&host_enabled_env, fake, &hosted, &mut screen, &|| {}).unwrap();

        (code, String::from_utf8(screen.out).unwrap())
    }

    #[derive(Default)]
    struct Held {
        inner: Fake,
        revived: std::cell::Cell<u32>,
    }

    impl SessionApi for Held {
        fn call(&self, method: &str, path: &str, body: Option<&[u8]>) -> Option<Reply> {
            self.inner.call(method, path, body)
        }

        fn attach(&self, ws: &str) -> Option<Box<dyn Read>> {
            self.inner.attach(ws)
        }

        fn held(&self, _id: &str) -> bool {
            true
        }

        fn revive(&self) {
            self.revived.set(self.revived.get().saturating_add(1));
        }
    }

    #[test]
    fn a_held_agent_waits_for_the_host_and_is_not_started_twice() {
        let mut bytes = frame(0, "back");
        bytes.extend(frame(1, r#"{"code":0,"signal":null}"#));
        let mut fake = Fake::default();
        fake.replies.borrow_mut().push_back(None);
        fake = fake
            .reply(200, "{}")
            .reply(200, "{}")
            .reply(200, LISTED_DOWN)
            .stream(bytes);
        let api = Held {
            inner: fake,
            ..Held::default()
        };
        let invoke = |args: &[String]| -> Result<AgentInvocation, InvocationError> {
            Ok(AgentInvocation {
                cmd: std::iter::once("claude".to_owned())
                    .chain(args.iter().cloned())
                    .collect(),
                cwd: PathBuf::from("/work"),
                env: Vars::new(),
                launch_env: Vec::new(),
            })
        };
        let env = Vars::new();
        let hosted = Hosted {
            ws: "w",
            meta: Path::new("/m"),
            extra: &[],
            invoke: &invoke,
            env: &env,
        };
        let mut screen = Screen::default();
        let code = run_hosted(&host_enabled_env, &api, &hosted, &mut screen, &|| {}).unwrap();

        assert_eq!((code, api.revived.get()), (Some(0), 1));
        assert!(String::from_utf8(screen.out).unwrap().ends_with("back"));
    }

    #[test]
    fn a_held_session_is_sized_once_the_host_is_back() {
        let mut fake = Fake::default();
        fake.replies.borrow_mut().extend([None, None]);
        fake = fake
            .reply(200, r#"{"sessions":[]}"#)
            .reply(200, "{}")
            .reply(200, r#"{"sessions":[]}"#)
            .stream(frame(1, r#"{"code":0,"signal":null}"#));
        let api = Held {
            inner: fake,
            ..Held::default()
        };
        let joined = join_running(&api, "orchestration-root", &mut Screen::default(), &|| {});
        let paths = api.inner.paths();

        assert_eq!((joined, api.revived.get()), (Some(0), 1));
        assert_eq!(
            paths[..4],
            [
                "GET /session",
                "GET /session",
                "GET /session",
                "POST /session/orchestration-root/resize",
            ]
        );
    }

    #[test]
    fn a_held_agent_the_host_refuses_says_why_and_is_not_started() {
        let api = Held {
            inner: Fake::default().reply(409, "old build"),
            ..Held::default()
        };
        let invoke = |args: &[String]| -> Result<AgentInvocation, InvocationError> {
            Ok(AgentInvocation {
                cmd: args.to_vec(),
                cwd: PathBuf::from("/work"),
                env: Vars::new(),
                launch_env: Vec::new(),
            })
        };
        let env = Vars::new();
        let hosted = Hosted {
            ws: "w",
            meta: Path::new("/m"),
            extra: &[],
            invoke: &invoke,
            env: &env,
        };
        let mut screen = Screen::default();
        let code = run_hosted(&host_enabled_env, &api, &hosted, &mut screen, &|| {}).unwrap();

        assert_eq!(code, Some(1));
        assert!(
            String::from_utf8(screen.out)
                .unwrap()
                .contains("409 old build")
        );
    }

    #[test]
    fn a_dropped_stream_revives_a_host_that_went_away() {
        let mut fake = Fake::default();
        fake.replies.borrow_mut().push_back(None);
        fake = fake
            .reply(200, LISTED_DOWN)
            .stream(frame(0, "a"))
            .stream(frame(1, r#"{"code":0,"signal":null}"#));
        let api = Held {
            inner: fake,
            ..Held::default()
        };
        let mut screen = Screen::default();

        assert_eq!(
            (
                attach_loop(&api, "agent-w", &mut screen, &|| {}),
                api.revived.get()
            ),
            (0, 1)
        );
    }

    const LISTED_DOWN: &str =
        r#"{"sessions":[{"id":"agent-w","pid":null,"running":false,"supervised":false}]}"#;
    const LISTED_UP: &str =
        r#"{"sessions":[{"id":"agent-w","pid":7,"running":true,"supervised":true}]}"#;
    const LISTED_PROPOSE_UP: &str =
        r#"{"sessions":[{"id":"propose-w","pid":7,"running":true,"supervised":false}]}"#;
    const LISTED_PROPOSE_DOWN: &str =
        r#"{"sessions":[{"id":"propose-w","pid":null,"running":false,"supervised":false}]}"#;
    const LISTED_WAITING: &str =
        r#"{"sessions":[{"id":"agent-w","pid":null,"running":false,"supervised":true}]}"#;

    #[test]
    fn the_spawn_request_carries_the_supervised_argv_around_the_marker() {
        let fake = Fake::default().reply(200, "{}");
        let _ran = run(&fake, false);
        let (method, path, body) = fake.calls.borrow()[0].clone();

        assert_eq!((method.as_str(), path.as_str()), ("POST", "/session/spawn"));
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap(),
            json!({
                "id": "agent-w",
                "cwd": "/work",
                "env": { "A": "new", "HOME": "/h" },
                "rows": 30,
                "cols": 100,
                "supervise": {
                    "ws": "w",
                    "meta": "/m",
                    "head": ["claude"],
                    "extra": ["--continue"],
                    "tail": ["--name", "w"],
                    "launchEnv": ["A"],
                },
            })
        );
    }

    #[test]
    fn output_is_shown_and_a_session_that_stays_down_is_reaped() {
        let mut bytes = frame(0, "hel");
        bytes.extend(frame(0, "lo"));
        bytes.extend(frame(1, r#"{"code":3,"signal":null}"#));
        let fake = Fake::default()
            .reply(200, "{}")
            .reply(200, LISTED_DOWN)
            .stream(bytes);

        assert_eq!(run(&fake, false), (Some(3), "hello".to_owned()));
        assert_eq!(
            fake.paths(),
            [
                "POST /session/spawn",
                "GET /session",
                "POST /session/agent-w/reap"
            ]
        );
    }

    #[test]
    fn a_restarted_agent_is_attached_again() {
        let first = [frame(0, "one "), frame(1, r#"{"code":1,"signal":null}"#)].concat();
        let second = [frame(0, "two"), frame(1, r#"{"code":0,"signal":null}"#)].concat();
        let fake = Fake::default()
            .reply(200, "{}")
            .reply(200, LISTED_WAITING)
            .reply(200, LISTED_UP)
            .reply(200, LISTED_DOWN)
            .stream(first)
            .stream(second);

        assert_eq!(run(&fake, false), (Some(0), "one two".to_owned()));
        assert_eq!(
            fake.paths(),
            [
                "POST /session/spawn",
                "GET /session",
                "GET /session",
                "GET /session",
                "POST /session/agent-w/reap",
            ]
        );
    }

    #[test]
    fn a_stream_that_drops_reattaches_while_the_session_runs() {
        let fake = Fake::default()
            .reply(200, "{}")
            .reply(200, LISTED_UP)
            .reply(200, LISTED_DOWN)
            .stream(frame(0, "a"))
            .stream(frame(0, "b"));

        assert_eq!(run(&fake, false), (Some(1), "ab".to_owned()));
    }

    #[rstest]
    #[case::already_running(409, "session w already running", true)]
    #[case::another_conflict(409, "session ended", false)]
    #[case::failed(500, "boom", false)]
    fn only_a_started_or_running_session_is_attached(
        #[case] status: u16,
        #[case] body: &str,
        #[case] hosted: bool,
    ) {
        let fake = Fake::default().reply(status, body);

        assert_eq!(run(&fake, false).0.is_some(), hosted);
    }

    #[test]
    fn a_wrapper_that_hides_the_marker_is_not_hosted() {
        let fake = Fake::default().reply(200, "{}");

        assert_eq!(run(&fake, true).0, None);
        assert!(fake.calls.borrow().is_empty());
    }

    #[rstest]
    #[case::running(
        r#"{"sessions":[{"id":"orchestration-root","running":true}]}"#,
        Some(0),
        "hi"
    )]
    #[case::ended(
        r#"{"sessions":[{"id":"orchestration-root","running":false}]}"#,
        None,
        ""
    )]
    #[case::absent(r#"{"sessions":[]}"#, None, "")]
    fn only_a_running_session_is_joined(
        #[case] list: &str,
        #[case] code: Option<i32>,
        #[case] shown: &str,
    ) {
        let output = [frame(0, "hi"), frame(1, r#"{"code":0,"signal":null}"#)].concat();
        let fake = Fake::default()
            .reply(200, list)
            .reply(200, "{}")
            .reply(200, r#"{"sessions":[]}"#)
            .stream(output);
        let mut screen = Screen::default();
        let joined = join_running(&fake, "orchestration-root", &mut screen, &|| {});

        assert_eq!((joined, screen.out), (code, shown.as_bytes().to_vec()));
        assert_eq!(
            fake.paths()
                .contains(&"POST /session/orchestration-root/resize".to_owned()),
            code.is_some()
        );
    }

    #[test]
    fn no_answer_from_the_host_is_not_hosted() {
        assert_eq!(run(&Fake::default(), false).0, None);
    }

    #[rstest]
    #[case::unset(&[], true)]
    #[case::no_server(&[("OVERBRIDGE_NO_SERVER", "1")], false)]
    #[case::empty_no_server(&[("OVERBRIDGE_NO_SERVER", "")], true)]
    fn the_host_is_asked_unless_the_server_is_off(
        #[case] vars: &[(&str, &str)],
        #[case] want: bool,
    ) {
        let var = |name: &str| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        };

        assert_eq!(enabled(&var), want);
    }

    #[rstest]
    #[case::running(LISTED_PROPOSE_UP, Some(true))]
    #[case::ended(LISTED_PROPOSE_DOWN, Some(false))]
    #[case::not_listed(LISTED_UP, Some(false))]
    fn the_review_session_is_open_only_while_it_runs(
        #[case] body: &str,
        #[case] want: Option<bool>,
    ) {
        let fake = Fake::default().reply(200, body);

        assert_eq!(session_running(&fake, "propose-w"), want);
    }

    #[test]
    fn a_host_that_does_not_answer_cannot_say_the_review_is_open() {
        assert_eq!(session_running(&Fake::default(), "propose-w"), None);
    }

    #[test]
    fn a_review_pane_is_spawned_then_shown_until_it_ends() {
        let fake = Fake::default()
            .reply(200, "{}")
            .reply(200, LISTED_PROPOSE_DOWN)
            .stream([frame(0, "diff"), frame(1, r#"{"code":0,"signal":null}"#)].concat());
        let mut screen = Screen::default();
        let body = json!({ "id": "propose-w", "argv": ["ob", "propose-ui"], "cwd": "/work" });
        let code = host_pane(&fake, "propose-w", &body, &mut screen, &|| {});

        assert_eq!(
            (code, String::from_utf8(screen.out).unwrap()),
            (Some(0), "diff".to_owned())
        );
        assert_eq!(
            fake.paths(),
            [
                "POST /session/spawn",
                "GET /session",
                "POST /session/propose-w/reap"
            ]
        );
    }

    #[test]
    fn a_review_pane_the_host_refuses_is_not_shown() {
        let fake = Fake::default().reply(500, "boom");
        let mut screen = Screen::default();

        assert_eq!(
            host_pane(&fake, "propose-w", &json!({}), &mut screen, &|| {}),
            None
        );
    }

    #[test]
    fn the_keyboard_calls_are_the_hosts_routes() {
        let fake = Fake::default();
        assert!(!forward_input(&fake, "w", b"ls\r"));
        assert!(!resize(&fake, "w", TermSize { rows: 2, cols: 3 }));
        assert!(!terminate(&fake, "w"));
        let calls = fake.calls.borrow().clone();

        assert_eq!(
            calls,
            [
                (
                    "POST".to_owned(),
                    "/session/agent-w/input".to_owned(),
                    "ls\r".to_owned()
                ),
                (
                    "POST".to_owned(),
                    "/session/agent-w/resize".to_owned(),
                    r#"{"rows":2,"cols":3}"#.to_owned()
                ),
                (
                    "POST".to_owned(),
                    "/session/agent-w/signal".to_owned(),
                    r#"{"signal":"term"}"#.to_owned()
                ),
            ]
        );
    }
}
