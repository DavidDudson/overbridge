//! The fake session host on its own socket, speaking `ob-pty`'s wire: one JSON request line a connection, one reply
//! line, and after `attach` the output frames.

use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;

use ob_frame::{TAG_OUTPUT, encode};
use serde_json::{Value, json};

use crate::scenario::Scenario;
use crate::server::{Shared, State, locked};

/// The host's own limit on a request line.
const REQUEST_MAX: u64 = 1 << 20;

fn text<'request>(request: &'request Value, key: &str) -> &'request str {
    request.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// `input` carries `text` and `bytes`, written in that order.
fn input_of(request: &Value) -> Vec<u8> {
    let bytes = request
        .get("bytes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|byte| u8::try_from(byte.as_u64()?).ok());

    text(request, "text").bytes().chain(bytes).collect()
}

fn line(stream: &mut UnixStream, body: &Value) -> io::Result<()> {
    stream.write_all(format!("{body}\n").as_bytes())
}

fn missing(id: &str) -> Value {
    json!({ "error": format!("the fixture has no session {id}") })
}

fn answer(state: &mut State, request: &Value) -> Value {
    let id = text(request, "id");
    let (scenario, table) = state.served();
    match text(request, "op") {
        "list" => {
            let sessions: Vec<Value> = state
                .host
                .list(scenario, &table)
                .into_iter()
                .map(|id| json!({ "id": id, "running": true }))
                .collect();

            json!({ "ok": true, "sessions": sessions })
        }
        "spawn" => {
            state.host.spawn(id);

            json!({ "ok": true, "id": id })
        }
        "input" => {
            let Some(steps) = state.host.input(scenario, &table, id, &input_of(request)) else {
                return missing(id);
            };
            // the step acts on the typing agent's workspace
            let args = json!({ "ws": id.strip_prefix("agent-") });
            for step in steps {
                state.advance(step, &args);
            }

            json!({ "ok": true })
        }
        "signal" | "reap" => {
            state.host.end(id);

            json!({ "ok": true })
        }
        "resize" | "reapworkspace" => json!({ "ok": true }),
        other => json!({ "error": format!("the fixture has no op {other}") }),
    }
}

fn attach(mut stream: UnixStream, shared: &Shared, id: &str) -> io::Result<()> {
    let attached = {
        let mut state = locked(shared);
        let (scenario, table) = state.served();

        state.host.attach(scenario, &table, id)
    };
    let Some((replay, chunks)) = attached else {
        return line(&mut stream, &missing(id));
    };
    line(&mut stream, &json!({ "ok": true }))?;
    stream.write_all(&encode(TAG_OUTPUT, &replay))?;
    // ends when the session does, or with the first chunk a gone client refuses
    for chunk in chunks {
        stream.write_all(&encode(TAG_OUTPUT, &chunk))?;
    }

    Ok(())
}

/// A connection a thread, until the process ends.
pub(crate) fn serve(listener: &UnixListener, shared: &Shared) {
    for stream in listener.incoming().flatten() {
        let connection = Arc::clone(shared);
        std::thread::spawn(move || {
            // a client that leaves mid-stream is nothing to report
            let _gone = handle(stream, &connection);
        });
    }
}

fn handle(mut stream: UnixStream, shared: &Shared) -> io::Result<()> {
    if locked(shared).served().0 == Scenario::Offline {
        return Ok(());
    }
    let mut request = String::new();
    BufReader::new(stream.try_clone()?.take(REQUEST_MAX)).read_line(&mut request)?;
    let Ok(request) = serde_json::from_str::<Value>(&request) else {
        return line(&mut stream, &json!({ "error": "bad request" }));
    };
    if text(&request, "op") == "attach" {
        return attach(stream, shared, text(&request, "id"));
    }

    let body = answer(&mut locked(shared), &request);

    line(&mut stream, &body)
}
