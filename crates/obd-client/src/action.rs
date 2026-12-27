//! The action API from a frontend: forward one mutation to the daemon instead of running it here.
//!
//! `Client::send_action` is the one call the CLI, the GUI and the TUI share. A daemon that is down, too old to host
//! actions is `Sent::Unreachable`, so the caller keeps its local path; a refusal is the daemon's answer and a
//! daemon that took the request but did not answer well is `Sent::Indeterminate`: neither is retried locally.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ob_action::{Action, ROUTE, Refusal, Request, Response, SCHEMA_VERSION};
use serde_json::{Map, Value};

use crate::{CallOptions, Client};

/// How long a call waits for the daemon to run the action.
const ACTION_TIMEOUT: Duration = Duration::from_secs(120);

/// A call that failed after this long was waiting on a daemon that took the request, not failing to connect.
const CONNECT_BOUND: Duration = Duration::from_secs(5);

/// How a forwarded action ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// The daemon ran it, or had run this key before.
    Done(Response),
    /// The daemon refused it: a schema mismatch, an unknown action or bad arguments.
    Refused(Refusal),
    /// No daemon to ask, or one without the route; run the command here.
    Unreachable,
    /// The daemon may have run it but did not answer well (a timeout, a 5xx, a garbled reply): never run it again here.
    Indeterminate(String),
}

/// Whether this process may forward: not when the daemon started it to run an action, or it would ask itself.
#[must_use]
pub fn forwarding_allowed(env: impl Fn(&str) -> Option<String>) -> bool {
    env(ob_action::LOCAL_VAR).is_none_or(|value| value.is_empty())
}

/// Forward `action` with `args` over `client`; `call` is the asking frontend's id and the idempotency key, and a repeated key
/// returns the first answer without running twice.
#[must_use]
pub fn send_action(
    client: &Client,
    call: (&str, &str),
    action: Action,
    args: Map<String, Value>,
) -> Sent {
    post(client, call, action, args, None)
}

/// [`send_action` for a human decision](Action::needs_human): `token` is what [`human_token`] read.
#[must_use]
pub fn send_human_action(
    client: &Client,
    call: (&str, &str),
    action: Action,
    args: Map<String, Value>,
    token: &str,
) -> Sent {
    post(client, call, action, args, Some(token.to_owned()))
}

/// The human token of the daemon this client talks to, when this user may read it; None when there is none.
#[must_use]
pub fn human_token(client: &Client) -> Option<String> {
    let text = std::fs::read_to_string(
        ob_daemon_proto::files::meta_dir(&client.root).join(ob_action::HUMAN_TOKEN_FILE),
    )
    .ok()?;

    Some(text.trim().to_owned()).filter(|token| !token.is_empty())
}

/// The identity variables to send; a set but empty one names nothing, and the daemon refuses it.
fn carried_env(env: impl Fn(&str) -> Option<String>) -> BTreeMap<String, String> {
    ob_action::CARRIED_ENV
        .iter()
        .filter_map(|name| {
            env(name)
                .filter(|value| !value.is_empty())
                .map(|value| ((*name).to_owned(), value))
        })
        .collect()
}

fn post(
    client: &Client,
    call: (&str, &str),
    action: Action,
    args: Map<String, Value>,
    human_token: Option<String>,
) -> Sent {
    let (client_id, key) = call;
    let request = Request {
        version: SCHEMA_VERSION,
        action: action.name().to_owned(),
        args,
        idempotency_key: key.to_owned(),
        client_id: client_id.to_owned(),
        human_token,
        cwd: std::env::current_dir()
            .ok()
            .and_then(|dir| dir.to_str().map(str::to_owned)),
        env: carried_env(|name| std::env::var(name).ok()),
    };
    let Ok(body) = serde_json::to_string(&request) else {
        return Sent::Unreachable;
    };
    let opts = CallOptions {
        timeout: Some(ACTION_TIMEOUT),
        body: Some(body),
    };
    let started = Instant::now();
    let Some(reply) = client.call("POST", ROUTE, &opts) else {
        return if started.elapsed() >= CONNECT_BOUND {
            Sent::Indeterminate("the server did not answer in time".to_owned())
        } else {
            Sent::Unreachable
        };
    };
    match reply.status {
        200 => serde_json::from_str::<Response>(&reply.body).map_or_else(
            |_bad| Sent::Indeterminate("unreadable answer".to_owned()),
            Sent::Done,
        ),
        status @ (400 | 403 | 409) => Sent::Refused(Refusal {
            status,
            error: serde_json::from_str::<Value>(&reply.body)
                .ok()
                .and_then(|value| value.get("error")?.as_str().map(str::to_owned))
                .unwrap_or(reply.body),
        }),
        404 | 405 => Sent::Unreachable,
        status => Sent::Indeterminate(format!("the server answered {status}")),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::os::unix::net::UnixListener;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use obd::action_run::{ActionHandle, Ran, Runner, answer};
    use obd::version::BuildId;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn client(root: &Path) -> Client {
        Client {
            root: root.to_path_buf(),
            uid: 1000,
            runtime_dir: root.to_path_buf(),
            id: BuildId {
                version: "v1".to_owned(),
                build_time: None,
            },
            started_ms: 1,
            disabled: false,
            serve_cmd: vec![],
        }
    }

    /// The daemon's real action handler behind a socket, serving `connections` calls; only the command it would run is faked.
    fn daemon(
        sock: &Path,
        connections: usize,
        runs: &Arc<AtomicUsize>,
    ) -> std::thread::JoinHandle<()> {
        std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(sock).unwrap();
        let count = Arc::clone(runs);
        let runner: Runner = Arc::new(move |_words, _scene| {
            count.fetch_add(1, Ordering::SeqCst);
            Ran {
                ok: true,
                output: "iceboxed\n".to_owned(),
                error: String::new(),
            }
        });
        let handle = ActionHandle::new(runner).with_human(Arc::new(|given| given == "secret"));
        std::thread::spawn(move || {
            for _ in 0..connections {
                let (mut stream, _) = listener.accept().unwrap();
                let body = read_body(&mut stream);
                let (reply, _key) = answer(&handle, body.as_bytes());
                let text = format!(
                    "HTTP/1.1 {} X\r\ncontent-length: {}\r\n\r\n{}",
                    reply.status,
                    reply.body.len(),
                    reply.body
                );
                stream.write_all(text.as_bytes()).unwrap();
            }
        })
    }

    /// Read one whole request off `stream` and return its body.
    fn read_body(stream: &mut impl std::io::Read) -> String {
        let mut got = Vec::new();
        let mut buf = [0_u8; 4096];
        loop {
            let read = stream.read(&mut buf).unwrap();
            got.extend_from_slice(&buf[..read]);
            let text = String::from_utf8_lossy(&got).into_owned();
            let Some((head, rest)) = text.split_once("\r\n\r\n") else {
                continue;
            };
            let want = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .and_then(|digits| digits.parse::<usize>().ok())
                .unwrap_or(0);
            if rest.len() >= want {
                return rest.to_owned();
            }
        }
    }

    fn args() -> Map<String, Value> {
        json!({ "workspace": "w1" }).as_object().cloned().unwrap()
    }

    fn short_tmp() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("oa")
            .tempdir_in("/tmp")
            .unwrap()
    }

    fn call<'a>(client_id: &'a str, key: &'a str) -> (&'a str, &'a str) {
        (client_id, key)
    }

    #[test]
    fn an_empty_identity_variable_is_not_carried() {
        let carried = carried_env(|name| match name {
            "OVERBRIDGE_NAME" => Some(String::new()),
            "OVERBRIDGE_TAB" => Some("@root".to_owned()),
            _ => None,
        });

        assert_eq!(
            carried,
            BTreeMap::from([("OVERBRIDGE_TAB".to_owned(), "@root".to_owned())])
        );
    }

    #[test]
    fn two_frontends_sending_one_key_see_one_effect() {
        let tmp = short_tmp();
        let (gui, tui) = (client(tmp.path()), client(tmp.path()));
        let runs = Arc::new(AtomicUsize::new(0));
        let server = daemon(&gui.sock(), 2, &runs);

        let first = send_action(&gui, call("gui-1", "key-1"), Action::Icebox, args());
        let second = send_action(&tui, call("tui-1", "key-1"), Action::Icebox, args());
        server.join().unwrap();

        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(first, second);
        let Sent::Done(done) = first else {
            panic!("not done: {first:?}")
        };
        assert_eq!(done.output, "iceboxed\n");
    }

    #[test]
    fn two_frontends_approving_one_request_run_it_once() {
        let tmp = short_tmp();
        let (gui, tui) = (client(tmp.path()), client(tmp.path()));
        let runs = Arc::new(AtomicUsize::new(0));
        let server = daemon(&gui.sock(), 2, &runs);
        let shown = json!({ "id": "ab12", "digest": "d1" })
            .as_object()
            .cloned()
            .unwrap();

        let first = send_human_action(
            &gui,
            call("gui-1", "ab12:d1:once"),
            Action::RequestApprove,
            shown.clone(),
            "secret",
        );
        let second = send_human_action(
            &tui,
            call("tui-1", "ab12:d1:once"),
            Action::RequestApprove,
            shown,
            "secret",
        );
        server.join().unwrap();

        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(first, second);
    }

    #[test]
    fn a_bad_argument_is_a_refusal_not_a_fallback() {
        let tmp = short_tmp();
        let item = client(tmp.path());
        let runs = Arc::new(AtomicUsize::new(0));
        let server = daemon(&item.sock(), 1, &runs);
        let bad = json!({ "workspace": "--force" })
            .as_object()
            .cloned()
            .unwrap();

        let sent = send_action(&item, call("gui-1", "key-2"), Action::Icebox, bad);
        server.join().unwrap();

        assert_eq!(
            sent,
            Sent::Refused(Refusal {
                status: 400,
                error: "args.workspace must be a plain word".to_owned()
            })
        );
        assert_eq!(runs.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_server_error_is_never_a_fallback() {
        let tmp = short_tmp();
        let item = client(tmp.path());
        let sock = item.sock();
        std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            read_body(&mut stream);
            stream
                .write_all(b"HTTP/1.1 500 X\r\ncontent-length: 0\r\n\r\n")
                .unwrap();
        });

        let sent = send_action(&item, call("cli", "k"), Action::Rm, args());
        server.join().unwrap();

        assert_eq!(
            sent,
            Sent::Indeterminate("the server answered 500".to_owned())
        );
    }

    #[test]
    fn no_daemon_means_run_it_here() {
        let tmp = short_tmp();
        assert_eq!(
            send_action(&client(tmp.path()), call("cli", "k"), Action::Thaw, args()),
            Sent::Unreachable
        );
    }

    #[test]
    fn a_process_the_daemon_started_does_not_forward() {
        assert!(forwarding_allowed(|_| None));
        assert!(!forwarding_allowed(|key| {
            (key == ob_action::LOCAL_VAR).then(|| "1".to_owned())
        }));
    }
}
