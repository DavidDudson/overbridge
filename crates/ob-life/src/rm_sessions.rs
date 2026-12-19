//! The last step of a removal: end the PTY sessions of the removed workspace on the hosts that hold them (obd's session host and the
//! standalone `ptyd` of the GUI), so none outlives the workspace. Best effort: a host that is not running has nothing to reap.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, SystemTime};

use ob_cli::Env;
use serde_json::{Value, json};

use crate::hosted::SessionApi;
use crate::hosted_net::SocketApi;

/// How long the standalone host may take to answer the one request.
const PTYD_LIMIT: Duration = Duration::from_secs(5);

/// The warnings of reaping `ws` on obd's host (when it answers) and on the `ptyd` at `ptyd_sock`; empty when both reaped or neither runs.
pub(crate) fn reap_workspace(
    obd: Option<&dyn SessionApi>,
    ptyd_sock: &Path,
    ws: &str,
) -> Vec<String> {
    let mut warnings = Vec::new();

    if let Some(reply) = obd.and_then(|api| {
        api.call("POST", &format!("/session/workspace/{ws}/reap"), None)
    }) && reply.status != 200
    {
        warnings.push(format!(
            "obd could not end the sessions of {ws}: {} {}",
            reply.status, reply.body
        ));
    }
    if let Some(Value::String(text)) = ptyd_reap(ptyd_sock, ws).and_then(|reply| reply.get("error").cloned()) {
        warnings.push(format!("ptyd could not end the sessions of {ws}: {text}"));
    }

    warnings
}

/// One `reapworkspace` request to `ptyd`; none when nothing listens.
fn ptyd_reap(sock: &Path, ws: &str) -> Option<Value> {
    let mut stream = UnixStream::connect(sock).ok()?;
    stream.set_read_timeout(Some(PTYD_LIMIT)).ok()?;
    stream.set_write_timeout(Some(PTYD_LIMIT)).ok()?;
    let mut line = json!({ "op": "reapworkspace", "ws": ws }).to_string();
    line.push('\n');
    stream.write_all(line.as_bytes()).ok()?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).ok()?;

    serde_json::from_str(&answer).ok()
}

/// Reap `ws` on the real hosts of `env`, writing what went wrong to `err`.
pub(crate) fn reap_sessions(
    env: &Env,
    var: &dyn Fn(&str) -> Option<String>,
    ws: &str,
    err: &mut dyn std::io::Write,
) {
    let client = obd_client::Client::from_env(
        var,
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        SystemTime::now(),
    );
    let headers = client
        .headers()
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
    let obd = SocketApi::new(client.sock(), headers);

    for warning in reap_workspace(Some(&obd), &env.meta().join("ptyd.sock"), ws) {
        drop(writeln!(err, "warning: {warning}"));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::os::unix::net::UnixListener;
    use std::thread;

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::hosted::Reply;

    struct Obd {
        status: u16,
        seen: RefCell<Vec<String>>,
    }

    impl SessionApi for Obd {
        fn call(&self, method: &str, path: &str, _body: Option<&[u8]>) -> Option<Reply> {
            self.seen.borrow_mut().push(format!("{method} {path}"));

            Some(Reply {
                status: self.status,
                body: "no".to_owned(),
            })
        }

        fn attach(&self, _ws: &str) -> Option<Box<dyn std::io::Read>> {
            None
        }
    }

    #[test]
    fn both_hosts_are_asked_to_end_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("p.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let ptyd = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
            stream.write_all(b"{\"ok\":true,\"reaped\":[]}\n").unwrap();

            line
        });
        let obd = Obd { status: 200, seen: RefCell::default() };

        let warnings = reap_workspace(Some(&obd), &sock, "w1");

        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(*obd.seen.borrow(), ["POST /session/workspace/w1/reap"]);
        assert_eq!(ptyd.join().unwrap(), "{\"op\":\"reapworkspace\",\"ws\":\"w1\"}\n");
    }

    #[test]
    fn a_refusal_is_a_warning_and_a_host_that_is_down_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let obd = Obd { status: 500, seen: RefCell::default() };

        assert_eq!(
            reap_workspace(Some(&obd), &dir.path().join("none.sock"), "w1"),
            ["obd could not end the sessions of w1: 500 no"]
        );
        assert_eq!(
            reap_workspace(None, &dir.path().join("none.sock"), "w1"),
            Vec::<String>::new()
        );
    }
}
