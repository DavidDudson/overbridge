//! The daemon's wire over a scripted terminal: a client that goes away loses nothing, the config's cap holds, errors are replies.

mod support;

use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::thread;

use ob_pty::serve::{TAG_EXIT, TAG_OUTPUT, connection};
use ob_pty::{Host, Signal, Size};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use support::{FakePty, spec};

type Client = BufReader<UnixStream>;

/// Send one request line the way a client does and hand back what the server writes.
fn connect(host: &Arc<Host>, request: &str) -> io::Result<Client> {
    let (client, remote) = UnixStream::pair()?;
    let shared = Arc::clone(host);
    thread::spawn(move || connection(&shared, remote));
    let mut writer = client.try_clone()?;
    writer.write_all(request.as_bytes())?;
    writer.write_all(b"\n")?;

    Ok(BufReader::new(client))
}

fn reply(client: &mut Client) -> io::Result<Value> {
    let mut line = String::new();
    client.read_line(&mut line)?;

    Ok(serde_json::from_str(&line)?)
}

fn call(host: &Arc<Host>, request: &Value) -> io::Result<Value> {
    reply(&mut connect(host, &request.to_string())?)
}

fn frame(client: &mut Client) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0_u8; 5];
    client.read_exact(&mut head)?;
    let [tag, first, second, third, fourth] = head;
    let len = usize::try_from(u32::from_be_bytes([first, second, third, fourth]))
        .map_err(io::Error::other)?;
    let mut payload = vec![0_u8; len];
    client.read_exact(&mut payload)?;

    Ok((tag, payload))
}

fn attach(host: &Arc<Host>) -> io::Result<Client> {
    let mut client = connect(host, &json!({ "op": "attach", "id": "agent" }).to_string())?;
    assert_eq!(
        reply(&mut client)?,
        json!({ "ok": true }),
        "attach accepted"
    );

    Ok(client)
}

/// A copy of what the scripted terminal recorded.
fn snapshot<Item: Clone>(cell: &Mutex<Item>) -> io::Result<Item> {
    cell.lock()
        .map(|guard| guard.clone())
        .map_err(|err| io::Error::other(err.to_string()))
}

fn spawn_request() -> Value {
    let spec = spec();

    json!({ "op": "spawn", "id": "agent", "argv": spec.argv, "cwd": spec.cwd })
}

fn host_with(cap: usize) -> io::Result<(Arc<Host>, FakePty)> {
    let pty = FakePty::default();
    let host = Arc::new(Host::new(Box::new(pty.clone()), cap));
    let spawned = call(&host, &spawn_request())?;
    assert_eq!(spawned.get("ok"), Some(&json!(true)), "spawned: {spawned}");

    Ok((host, pty))
}

#[test]
fn a_gui_that_dies_leaves_the_session_and_its_screen_for_the_next_one() -> io::Result<()> {
    let (host, pty) = host_with(1024)?;
    let mut fake = pty.take();
    let mut first = attach(&host)?;
    fake.emit(b"screen").map_err(io::Error::other)?;
    assert_eq!(
        frame(&mut first)?,
        (TAG_OUTPUT, b"screen".to_vec()),
        "live to the first GUI"
    );
    drop(first);

    fake.emit(b"+more").map_err(io::Error::other)?;
    let mut second = attach(&host)?;
    let mut seen = Vec::new();
    while seen.len() < b"screen+more".len() {
        let (tag, bytes) = frame(&mut second)?;
        assert_eq!(tag, TAG_OUTPUT, "output until the exit");
        seen.extend(bytes);
    }
    assert_eq!(seen, b"screen+more".to_vec(), "the whole screen, once");

    fake.finish(0).map_err(io::Error::other)?;
    let (tag, payload) = frame(&mut second)?;
    assert_eq!(tag, TAG_EXIT, "exit frame");
    assert_eq!(
        serde_json::from_slice::<Value>(&payload)?,
        json!({ "code": 0, "signal": null }),
        "exit info"
    );

    Ok(())
}

#[test]
fn the_cap_from_config_bounds_what_a_late_client_replays() -> io::Result<()> {
    let (host, pty) = host_with(8)?;
    let fake = pty.take();
    let mut probe = attach(&host)?;
    fake.emit(b"0123456789ABCDEF").map_err(io::Error::other)?;
    assert_eq!(frame(&mut probe)?.0, TAG_OUTPUT, "the pump took it in");

    let mut late = attach(&host)?;
    assert_eq!(
        frame(&mut late)?,
        (
            TAG_OUTPUT,
            b"89ABCDEF\x1b[?1l\x1b[?25h\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1005l\x1b[?1006l\x1b[?1015l\x1b[?1016l\x1b[?2004l\x1b[<32u\x1b[=0;1u".to_vec()
        ),
        "the newest 8 bytes, then the terminal modes the dropped bytes may have set"
    );

    Ok(())
}

#[test]
fn input_resize_and_signal_reach_the_child_and_list_reports_it() -> io::Result<()> {
    let (host, pty) = host_with(1024)?;
    let fake = pty.take();
    let ok = json!({ "ok": true });

    assert_eq!(
        call(
            &host,
            &json!({ "op": "input", "id": "agent", "text": "ls\r" })
        )?,
        ok,
        "input"
    );
    assert_eq!(
        call(
            &host,
            &json!({ "op": "resize", "id": "agent", "rows": 50, "cols": 120 })
        )?,
        ok,
        "resize"
    );
    assert_eq!(
        call(
            &host,
            &json!({ "op": "signal", "id": "agent", "signal": "term" })
        )?,
        ok,
        "signal"
    );
    assert_eq!(snapshot(&fake.written)?, b"ls\r".to_vec(), "keystrokes");
    assert_eq!(
        snapshot(&fake.sizes)?,
        vec![Size {
            rows: 50,
            cols: 120
        }],
        "size"
    );
    assert_eq!(snapshot(&fake.signals)?, vec![Signal::Term], "signals");
    assert_eq!(
        call(&host, &json!({ "op": "list" }))?,
        json!({ "ok": true, "sessions": [{ "id": "agent", "pid": 4242, "running": true, "exit": null }] }),
        "list"
    );

    Ok(())
}

#[test]
fn input_bytes_that_are_not_text_reach_the_child_after_the_text() -> io::Result<()> {
    let (host, pty) = host_with(1024)?;
    let fake = pty.take();

    let reply = call(
        &host,
        &json!({ "op": "input", "id": "agent", "text": "\u{1b}[M", "bytes": [35, 200, 255] }),
    )?;

    assert_eq!(reply, json!({ "ok": true }));
    assert_eq!(snapshot(&fake.written)?, vec![27, 91, 77, 35, 200, 255]);

    Ok(())
}

#[test]
fn a_bad_request_or_an_unknown_session_is_an_error_reply() -> io::Result<()> {
    let (host, _pty) = host_with(1024)?;

    let unknown = call(&host, &json!({ "op": "input", "id": "nope", "text": "x" }))?;
    assert!(unknown.get("error").is_some(), "unknown session: {unknown}");
    let garbage = reply(&mut connect(&host, "not json")?)?;
    assert!(
        garbage
            .get("error")
            .and_then(Value::as_str)
            .is_some_and(|text| text.starts_with("bad request")),
        "garbage: {garbage}"
    );
    let twice = call(&host, &spawn_request())?;
    assert!(
        twice.get("error").is_some(),
        "a running id is refused: {twice}"
    );

    Ok(())
}

#[test]
fn an_exit_reaches_the_gui_even_while_a_descendant_holds_the_terminal() -> io::Result<()> {
    let (host, pty) = host_with(1024)?;
    let fake = pty.take();
    let mut gui = attach(&host)?;
    fake.exit_leaving_stream_open(7).map_err(io::Error::other)?;

    let (tag, payload) = frame(&mut gui)?;
    assert_eq!(tag, TAG_EXIT, "exit frame");
    assert_eq!(
        serde_json::from_slice::<Value>(&payload)?,
        json!({ "code": 7, "signal": null }),
        "exit info"
    );

    Ok(())
}

fn attach_as(
    host: &Arc<Host>,
    client: &str,
    mode: &str,
    take: bool,
) -> io::Result<(Client, Value)> {
    let request =
        json!({ "op": "attach", "id": "agent", "client": client, "mode": mode, "take": take });
    let mut stream = connect(host, &request.to_string())?;
    let answer = reply(&mut stream)?;

    Ok((stream, answer))
}

fn input_as(host: &Arc<Host>, client: &str, text: &str) -> io::Result<Value> {
    call(
        host,
        &json!({ "op": "input", "id": "agent", "client": client, "text": text }),
    )
}

#[test]
fn a_gui_and_a_tui_share_one_session_and_only_the_controller_types() -> io::Result<()> {
    let (host, pty) = host_with(1024)?;
    let fake = pty.take();
    let (mut gui, accepted) = attach_as(&host, "gui", "control", false)?;
    assert_eq!(accepted, json!({ "ok": true }), "the first controller");
    let (mut tui, viewing) = attach_as(&host, "tui", "view", false)?;
    assert_eq!(viewing, json!({ "ok": true }), "any number of viewers");
    let (_refused, claim) = attach_as(&host, "tui2", "control", false)?;
    assert_eq!(
        claim
            .get("error")
            .and_then(Value::as_str)
            .map(|text| text.contains("gui")),
        Some(true),
        "a second controller is refused, naming the holder: {claim}"
    );

    fake.emit(b"hi").map_err(io::Error::other)?;
    assert_eq!(
        frame(&mut gui)?,
        (TAG_OUTPUT, b"hi".to_vec()),
        "the controller sees output"
    );
    assert_eq!(
        frame(&mut tui)?,
        (TAG_OUTPUT, b"hi".to_vec()),
        "so does the viewer"
    );

    assert_eq!(input_as(&host, "gui", "a")?, json!({ "ok": true }));
    assert!(
        input_as(&host, "tui", "b")?.get("error").is_some(),
        "the viewer's input is refused"
    );
    assert_eq!(
        snapshot(&fake.written)?,
        b"a".to_vec(),
        "only the controller's input arrived"
    );

    Ok(())
}

#[test]
fn an_explicit_take_hands_input_to_the_new_controller() -> io::Result<()> {
    let (host, pty) = host_with(1024)?;
    let fake = pty.take();
    let (_gui, accepted) = attach_as(&host, "gui", "control", false)?;
    assert_eq!(accepted, json!({ "ok": true }));
    assert_eq!(input_as(&host, "gui", "a")?, json!({ "ok": true }));

    let (_taken, took) = attach_as(&host, "tui", "control", true)?;
    assert_eq!(took, json!({ "ok": true }), "an explicit take");
    assert!(
        input_as(&host, "gui", "c")?.get("error").is_some(),
        "the old controller is now a viewer"
    );
    assert_eq!(input_as(&host, "tui", "d")?, json!({ "ok": true }));
    assert_eq!(snapshot(&fake.written)?, b"ad".to_vec());

    Ok(())
}

#[test]
fn control_is_released_when_the_controller_goes_away() -> io::Result<()> {
    let (host, pty) = host_with(1024)?;
    let fake = pty.take();
    let (gui, accepted) = attach_as(&host, "gui", "control", false)?;
    assert_eq!(accepted, json!({ "ok": true }));
    drop(gui);
    // the server notices the closed stream when it next writes to it
    fake.emit(b"x").map_err(io::Error::other)?;

    let mut result = input_as(&host, "tui", "z")?;
    while result.get("error").is_some() {
        thread::yield_now();
        result = input_as(&host, "tui", "z")?;
    }
    assert_eq!(
        snapshot(&fake.written)?,
        b"z".to_vec(),
        "another client types once the controller is gone"
    );

    Ok(())
}
