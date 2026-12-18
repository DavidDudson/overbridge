//! The stdio loop: one JSON-RPC message per line in, one per line out.
//!
//! Requests run on their own threads, as the TypeScript
//! server's promises do, so a slow call does not hold up a ping and replies come in completion order.

use std::io::{self, BufRead, Write};
use std::sync::Mutex;

use crate::js;
use crate::json::Json;
use crate::server::{Request, Server, Who, parse_error};

fn send<Writer: Write>(out: &Mutex<Writer>, reply: &Json) {
    if let Ok(mut work) = out.lock() {
        // a closed pipe means the client is gone; the read loop ends on its own
        let _gone = writeln!(work, "{}", reply.stringify()).and_then(|()| work.flush());
    }
}

fn answer<Writer: Write>(server: &Server, who: Who, out: &Mutex<Writer>, line: &str) {
    match Request::parse_line(line) {
        None => send(out, &parse_error()),
        Some(req) => {
            if let Some(reply) = server.handle(who, &req) {
                send(out, &reply);
            }
        }
    }
}

/// Serve `input` until it closes, then wait for the calls still running.
///
/// # Errors
///
/// Returns the I/O error when reading a line from `input` fails.
pub fn serve<Ret: BufRead, Writer: Write + Send>(
    server: &Server,
    who: Who,
    mut input: Ret,
    out: Writer,
) -> io::Result<()> {
    let out = Mutex::new(out);

    std::thread::scope(|scope| {
        let mut buf = Vec::new();

        loop {
            buf.clear();

            if input.read_until(b'\n', &mut buf)? == 0 {
                return Ok(());
            }

            let line = String::from_utf8_lossy(&buf).into_owned();

            if !js::trim(&line).is_empty() {
                let shared = &out;
                scope.spawn(move || answer(server, who, shared, line.trim_end_matches('\n')));
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;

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

    /// A writer both the test and the server can see.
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
