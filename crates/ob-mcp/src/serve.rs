//! Each request runs on its own thread, so a slow call does not hold up a ping and replies come in completion order.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::js;
use crate::json::Json;
use crate::server::{Request, Server, Until, Who, parse_error};

fn send<Writer: Write>(out: &Mutex<Writer>, reply: &Json) -> bool {
    if let Ok(mut work) = out.lock() {
        // a closed pipe means the client is gone; the read loop ends on its own
        return writeln!(work, "{}", reply.stringify())
            .and_then(|()| work.flush())
            .is_ok();
    }

    false
}

fn list_changed() -> Json {
    Json::object([
        ("jsonrpc", Json::from("2.0")),
        ("method", Json::from("notifications/tools/list_changed")),
    ])
}

/// The stop flags of the cancellable calls still running, by request id.
#[derive(Default)]
struct Running(Mutex<BTreeMap<String, Arc<AtomicBool>>>);

impl Running {
    fn start(&self, id: Json) -> Call<'_> {
        let stop = Arc::new(AtomicBool::new(false));

        if let Ok(mut calls) = self.0.lock() {
            calls.insert(id.stringify(), Arc::clone(&stop));
        }

        Call {
            running: self,
            id,
            stop,
        }
    }

    /// Act on a `notifications/cancelled`; an id that is not running is ignored.
    fn cancel(&self, req: &Request) {
        let id = req
            .params
            .as_ref()
            .and_then(|params| params.get("requestId"));

        if let (Some(id), Ok(calls)) = (id, self.0.lock())
            && let Some(stop) = calls.get(&id.stringify())
        {
            stop.store(true, Ordering::Relaxed);
        }
    }

    fn cancel_all(&self) {
        if let Ok(calls) = self.0.lock() {
            for stop in calls.values() {
                stop.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// One registered call; dropping it forgets the id.
struct Call<'running> {
    running: &'running Running,
    id: Json,
    stop: Arc<AtomicBool>,
}

impl Drop for Call<'_> {
    fn drop(&mut self) {
        if let Ok(mut calls) = self.running.0.lock() {
            calls.remove(&self.id.stringify());
        }
    }
}

/// Reply to `req`, unless it was cancelled: a cancelled request gets none.
fn answer<Writer: Write>(
    server: &Server,
    who: Who,
    out: &Mutex<Writer>,
    req: &Request,
    call: Option<&Call<'_>>,
) {
    let stop = call.map(|call| &*call.stop);
    let mut until = Until {
        stop,
        receipt: None,
    };
    let reply = server.handle_until(who, req, &mut until);
    let stopped = || stop.is_some_and(|stop| stop.load(Ordering::Relaxed));

    if stopped() {
        return;
    }
    if let Some(reply) = reply
        && send(out, &reply)
    {
        if server.relists(who, req) {
            let _sent = send(out, &list_changed());
        }
        if !stopped()
            && let Some(receipt) = until.receipt
        {
            server.delivered(&receipt);
        }
    }
}

/// Serve `input` until it closes, then stop the cancellable calls and wait for the rest.
///
/// # Errors
/// Reading a line from `input` fails.
pub fn serve<Ret: BufRead, Writer: Write + Send>(
    server: &Server,
    who: Who,
    mut input: Ret,
    out: Writer,
) -> io::Result<()> {
    let out = Mutex::new(out);
    let running = Running::default();

    std::thread::scope(|scope| {
        let mut buf = Vec::new();

        let ended = loop {
            buf.clear();

            match input.read_until(b'\n', &mut buf) {
                Ok(0) => break Ok(()),
                Ok(_) => {}
                Err(err) => break Err(err),
            }

            let line = String::from_utf8_lossy(&buf).into_owned();

            if js::trim(&line).is_empty() {
                continue;
            }

            let Some(req) = Request::parse_line(line.trim_end_matches('\n')) else {
                let _sent = send(&out, &parse_error());
                continue;
            };

            if req.method.as_deref() == Some("notifications/cancelled") {
                running.cancel(&req);
                continue;
            }

            // registered here, so a cancellation on the next line finds it
            let call = req
                .id
                .clone()
                .filter(|_| server.cancellable(who, &req))
                .map(|id| running.start(id));
            let shared = &out;

            scope.spawn(move || answer(server, who, shared, &req, call.as_ref()));
        };

        running.cancel_all();

        ended
    })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::io::{BufReader, PipeReader, PipeWriter};
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::server::{Exec, Ran, Spill};
    use crate::table::Table;

    #[derive(Debug)]
    struct Echo;

    impl Exec for Echo {
        fn run(&self, argv: &[String]) -> Ran {
            Ran {
                code: 0,
                stdout: argv.join(" "),
                stderr: String::new(),
            }
        }
    }

    #[derive(Debug)]
    struct NoSpill;

    impl Spill for NoSpill {
        fn save(&self, _tool: &str, _text: &str) -> Option<String> {
            None
        }
    }

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .map_err(|err| io::Error::other(err.to_string()))?
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Reports each run, and ends one that can be stopped only once it is.
    #[derive(Debug)]
    struct Held(mpsc::Sender<bool>);

    impl Exec for Held {
        fn run(&self, _argv: &[String]) -> Ran {
            Echo.run(&[String::from("done")])
        }

        fn delivered(&self, _receipt: &str) {
            panic!("a stopped call delivers nothing");
        }

        fn run_until(&self, argv: &[String], stop: &AtomicBool) -> Ran {
            while !stop.load(Ordering::Relaxed) {
                thread::yield_now();
            }
            self.0.send(true).unwrap();

            self.run(argv)
        }
    }

    fn held(input: PipeReader, sink: Sink) -> mpsc::Receiver<bool> {
        let (stopped, seen) = mpsc::channel();

        thread::spawn(move || {
            let server = Server::new(
                Table::embedded().unwrap(),
                Box::new(Held(stopped)),
                Box::new(NoSpill),
            );
            serve(&server, Who::Workspace, BufReader::new(input), sink).unwrap();
        });

        seen
    }

    fn call(input: &mut PipeWriter, id: u8, tool: &str) {
        writeln!(
            input,
            r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{tool}"}}}}"#
        )
        .unwrap();
    }

    const LIMIT: Duration = Duration::from_secs(5);

    #[test]
    fn a_checkout_tells_the_client_to_list_the_tools_again() {
        let server = Server::new(
            Table::embedded().unwrap(),
            Box::new(Echo),
            Box::new(NoSpill),
        );
        let sink = Sink::default();
        let request = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"checkout","arguments":{"repo":"r","ref":"b"}}}"#;

        serve(&server, Who::Workspace, Cursor::new(request), sink.clone()).unwrap();

        let written = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
        assert_eq!(
            written.lines().nth(1),
            Some(r#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#)
        );
    }

    #[test]
    fn a_cancelled_inbox_wait_is_stopped_and_gets_no_reply() {
        let (read, mut input) = io::pipe().unwrap();
        let sink = Sink::default();
        let stopped = held(read, sink.clone());

        call(&mut input, 4, "inbox_wait");
        writeln!(
            input,
            r#"{{"jsonrpc":"2.0","method":"notifications/cancelled","params":{{"requestId":4}}}}"#
        )
        .unwrap();

        assert_eq!(stopped.recv_timeout(LIMIT), Ok(true));
        drop(input);
        // the sender goes with the server, after every reply is written
        assert_eq!(
            stopped.recv_timeout(LIMIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        assert_eq!(
            String::from_utf8(sink.0.lock().unwrap().clone()).unwrap(),
            ""
        );
    }

    #[test]
    fn a_client_that_leaves_stops_its_inbox_wait() {
        let (read, mut input) = io::pipe().unwrap();
        let stopped = held(read, Sink::default());

        call(&mut input, 4, "inbox_wait");
        drop(input);

        assert_eq!(stopped.recv_timeout(LIMIT), Ok(true));
    }

    #[derive(Debug)]
    struct Waited(mpsc::Sender<String>);

    impl Exec for Waited {
        fn run(&self, argv: &[String]) -> Ran {
            Ran {
                code: 0,
                stdout: argv.join(" "),
                stderr: String::from("receipt\n"),
            }
        }

        fn delivered(&self, receipt: &str) {
            self.0.send(String::from(receipt)).unwrap();
        }
    }

    struct Gone;

    impl Write for Gone {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn deliveries(out: impl Write) -> Vec<String> {
        let (delivered, seen) = mpsc::channel();
        let server = Server::new(
            Table::embedded().unwrap(),
            Box::new(Waited(delivered)),
            Box::new(NoSpill),
        );
        let req = Request::parse_line(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"inbox_wait"}}"#,
        )
        .unwrap();

        answer(&server, Who::Workspace, &Mutex::new(out), &req, None);
        drop(server);

        seen.iter().collect()
    }

    #[test]
    fn an_inbox_wait_is_delivered_only_once_its_reply_is_written() {
        assert_eq!(deliveries(Sink::default()), ["receipt"]);
        assert_eq!(deliveries(Gone), Vec::<String>::new());
    }

    fn run(input: &str) -> Vec<String> {
        let server = Server::new(
            Table::embedded().unwrap(),
            Box::new(Echo),
            Box::new(NoSpill),
        );
        let sink = Sink::default();
        serve(
            &server,
            Who::Workspace,
            Cursor::new(input.as_bytes().to_vec()),
            sink.clone(),
        )
        .unwrap();
        let mut lines: Vec<String> = String::from_utf8(sink.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        lines.sort();
        lines
    }

    #[test]
    fn each_line_gets_one_reply_and_a_notification_none() {
        let got = run(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n\n   \n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"nope\"}",
        );
        assert_eq!(
            got,
            [
                r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
                r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"method not found: nope"}}"#,
            ]
        );
    }

    #[test]
    fn a_line_that_is_no_object_is_a_parse_error_and_the_loop_goes_on() {
        let got = run("nope\n[1]\n{\"id\":3,\"method\":\"ping\"}\n");
        assert_eq!(got.len(), 3);
        assert_eq!(
            got.iter().filter(|left| left.contains("-32700")).count(),
            2,
            "{got:?}"
        );
        assert!(got.iter().any(|left| left.contains(r#""id":3"#)), "{got:?}");
    }

    #[test]
    fn a_call_runs_the_tool_and_replies_with_its_output() {
        let got = run(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"item_view\",\"arguments\":{\"id\":7}}}\r\n",
        );
        assert_eq!(
            got,
            [
                r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"item view 7"}],"isError":false}}"#
            ]
        );
    }
}
