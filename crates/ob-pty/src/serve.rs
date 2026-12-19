//! The wire of `ptyd`: one request per unix-socket connection, so a GUI that dies takes nothing with it.
//!
//! A request is one line of JSON (`{"op": "spawn" | "list" | "attach" | "input" | "resize" | "signal" | "reap" | "reapworkspace", ...}`) and the
//! reply is one line (`{"ok": true, ...}` or `{"error": "..."}`). After the reply to `attach` the connection carries frames,
//! `tag (1 byte) | length (u32 big endian) | payload`: the replay and then live output (tag 0), then the exit (tag 1,
//! `{"code", "signal"}`) and the end of the stream.
//!
//! `input` carries `text` (a JSON string) and `bytes` (an array of 0 to 255), written in that order; a terminal's own
//! reports, such as an X10 mouse event, are not always valid UTF-8, so a client sends those as `bytes`.
use std::collections::BTreeMap;
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::backend::Signal;
use crate::error::Failure;
use crate::host::Host;
use crate::session::Event;
use crate::spec::{Size, Spawn};

/// Frame tag: terminal output (the replay first, then live output).
pub const TAG_OUTPUT: u8 = 0;
/// Frame tag: the session ended; the payload is `{"code", "signal"}`.
pub const TAG_EXIT: u8 = 1;
/// The longest request line: a spawn spec or one paste of keystrokes.
const REQUEST_MAX: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SignalName {
    Term,
    Kill,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request {
    Spawn {
        id: String,
        argv: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        cwd: PathBuf,
        rows: Option<u16>,
        cols: Option<u16>,
    },
    List,
    Attach {
        id: String,
    },
    Input {
        id: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        bytes: Vec<u8>,
    },
    Resize {
        id: String,
        rows: u16,
        cols: u16,
    },
    Signal {
        id: String,
        signal: SignalName,
    },
    Reap {
        id: String,
    },
    ReapWorkspace {
        ws: String,
    },
}

/// One frame of the attach stream.
fn frame(tag: u8, payload: &[u8]) -> Vec<u8> {
    let len = u32::try_from(payload.len()).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(payload.len().saturating_add(5));
    out.push(tag);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);

    out
}

fn reply(stream: &mut UnixStream, body: &Value) -> io::Result<()> {
    let mut line = body.to_string();
    line.push('\n');

    stream.write_all(line.as_bytes())
}

fn failure(err: &Failure) -> Value {
    json!({ "error": err.to_string() })
}

fn done(result: Result<(), Failure>) -> Value {
    result.map_or_else(|err| failure(&err), |()| json!({ "ok": true }))
}

fn exit_json(info: &crate::backend::ExitInfo) -> Value {
    json!({ "code": info.code, "signal": info.signal })
}

/// Answer every request but `attach`, which streams.
fn answer(host: &Host, request: Request) -> Value {
    match request {
        Request::Spawn {
            id,
            argv,
            env,
            cwd,
            rows,
            cols,
        } => {
            let base = Size::default();
            let size = Size {
                rows: rows.unwrap_or(base.rows),
                cols: cols.unwrap_or(base.cols),
            };
            host.spawn(&id, &Spawn { argv, env, cwd }, size)
                .map_or_else(
                    |err| failure(&err),
                    |session| json!({ "ok": true, "id": id, "pid": session.pid() }),
                )
        }
        Request::List => json!({ "ok": true, "sessions": host.list().iter().map(|item| json!({
            "id": item.id,
            "pid": item.pid,
            "running": item.exit.is_none(),
            "exit": item.exit.as_ref().map(exit_json),
        })).collect::<Vec<_>>() }),
        Request::Attach { .. } => json!({ "error": "attach streams" }),
        Request::Input { id, text, bytes } => done(host.get(&id).and_then(|session| {
            let mut data = text.into_bytes();
            data.extend(bytes);
            session.write(&data)
        })),
        Request::Resize { id, rows, cols } => done(
            host.get(&id)
                .and_then(|session| session.resize(Size { rows, cols })),
        ),
        Request::Signal { id, signal } => {
            let signal = match signal {
                SignalName::Term => Signal::Term,
                SignalName::Kill => Signal::Kill,
            };
            done(host.get(&id).and_then(|session| session.signal(signal)))
        }
        Request::Reap { id } => done(host.reap(&id)),
        Request::ReapWorkspace { ws } => {
            let reaped = host.reap_workspace(&ws);

            json!({ "ok": true, "reaped": reaped.dropped, "kept": reaped.kept })
        }
    }
}

/// Send the replay, then live output, then the exit, until the client goes or the session ends.
fn stream_attach(host: &Host, id: &str, stream: &mut UnixStream) -> io::Result<()> {
    let session = match host.get(id) {
        Ok(session) => session,
        Err(err) => return reply(stream, &failure(&err)),
    };
    let attached = session.attach();
    reply(stream, &json!({ "ok": true }))?;
    if !attached.replay.is_empty() {
        stream.write_all(&frame(TAG_OUTPUT, &attached.replay))?;
    }
    while let Ok(event) = attached.events.recv() {
        match event {
            Event::Output(bytes) => stream.write_all(&frame(TAG_OUTPUT, &bytes))?,
            Event::Exit(info) => {
                return stream.write_all(&frame(TAG_EXIT, exit_json(&info).to_string().as_bytes()));
            }
        }
    }

    Ok(())
}

/// Serve one connection: read its request, answer it, and for `attach` keep streaming until it ends.
///
/// # Errors
///
/// Returns `Err` when the connection cannot be read or written; a client that leaves mid-stream returns `Err`, which the caller discards.
pub fn connection(host: &Host, mut stream: UnixStream) -> io::Result<()> {
    let mut line = String::new();
    BufReader::new(stream.try_clone()?.take(REQUEST_MAX)).read_line(&mut line)?;
    match serde_json::from_str::<Request>(&line) {
        Ok(Request::Attach { id }) => stream_attach(host, &id, &mut stream),
        Ok(request) => reply(&mut stream, &answer(host, request)),
        Err(err) => reply(
            &mut stream,
            &json!({ "error": format!("bad request: {err}") }),
        ),
    }
}
