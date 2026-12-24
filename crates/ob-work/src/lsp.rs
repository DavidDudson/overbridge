//! `overbridge lsp status|definition|references|hover|symbols|rename-preview`: ask the daemon's language server host.
//!
//! Positions are 1-based on the command line (as an editor shows them) and 0-based on the wire. The reply is the host's JSON,
//! printed as one line: `state` says `ready` (with `result`), `not-ready` (with the server's state and the time spent) or
//! the call failed. A server that is still indexing is never shown as an empty answer. Rename is a preview only: the edit the
//! server proposes is printed and never applied.

use ob_cli::Env;
use serde_json::{Value, json};

use crate::{Exit, Io, Server};

const USAGE: &str = "usage: overbridge lsp status | definition|references|hover <file> <line> <col> | symbols <file> [--query <text>] | diagnostics <file> [--wait <ms>] | rename-preview <file> <line> <col> <new-name>  (positions are 1-based. --lang <name> overrides the language the file's extension picks)";

/// What a sub-command asks the server.
#[derive(Debug, PartialEq)]
struct Query {
    method: &'static str,
    params: Value,
    file: String,
}

/// Why a call is refused before the daemon is asked.
#[derive(Debug, PartialEq, Eq)]
enum Bad {
    Usage,
    Position(String),
    Foreign(String),
}

impl Bad {
    fn message(&self) -> String {
        match self {
            Self::Usage => USAGE.to_owned(),
            Self::Position(text) => {
                format!("{text} is not a position. Lines and columns count from 1")
            }
            Self::Foreign(path) => format!("{path} is outside this workspace"),
        }
    }
}

pub(crate) fn run(env: &Env, server: &dyn Server, args: &[&str], io: &mut Io<'_>) -> Exit {
    let (lang, words) = match split_lang(args) {
        Ok(parts) => parts,
        Err(bad) => return fail(io, &bad.message()),
    };
    let reply = match words.as_slice() {
        ["status"] => server.get("/lsp/status"),
        ["diagnostics", rest @ ..] => match diagnostics_body(env, rest) {
            Ok(body) => server.post("/lsp/diagnostics", &body),
            Err(bad) => return fail(io, &bad.message()),
        },
        [sub, rest @ ..] => match query_of(env, sub, rest) {
            Ok(query) => server.post("/lsp/query", &body_of(lang.as_deref(), &query)),
            Err(bad) => return fail(io, &bad.message()),
        },
        [] => return fail(io, USAGE),
    };
    let Some((status, text)) = reply else {
        return fail(io, "the overbridge daemon does not answer");
    };

    if status == 200 {
        drop(writeln!(io.out, "{}", text.trim_end()));
        Exit::Code(0)
    } else {
        fail(
            io,
            &format!(
                "language server host answered {status}: {}",
                text.trim_end()
            ),
        )
    }
}

fn fail(io: &mut Io<'_>, message: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {message}"));

    Exit::Code(1)
}

/// The `--lang <name>` option taken out of the words.
fn split_lang<'a>(args: &[&'a str]) -> Result<(Option<String>, Vec<&'a str>), Bad> {
    let mut lang = None;
    let mut words = Vec::new();
    let mut rest = args.iter();

    while let Some(word) = rest.next() {
        if *word == "--lang" {
            lang = Some((*rest.next().ok_or(Bad::Usage)?).to_owned());
        } else {
            words.push(*word);
        }
    }

    Ok((lang, words))
}

fn body_of(lang: Option<&str>, query: &Query) -> String {
    let mut body = json!({"method": query.method, "params": query.params, "file": query.file});
    if let (Some(lang), Some(map)) = (lang, body.as_object_mut()) {
        map.insert("lang".to_owned(), json!(lang));
    }

    body.to_string()
}

/// The body of `POST /lsp/diagnostics`: the file and how many milliseconds to wait for the server.
fn diagnostics_body(env: &Env, rest: &[&str]) -> Result<String, Bad> {
    let (file, wait) = match rest {
        [file] => (file, 0),
        [file, "--wait", ms] => (file, ms.parse::<u32>().ok().ok_or(Bad::Usage)?),
        _ => return Err(Bad::Usage),
    };

    Ok(json!({"file": scoped(env, file)?, "waitMs": wait}).to_string())
}

fn query_of(env: &Env, sub: &str, rest: &[&str]) -> Result<Query, Bad> {
    let method = match sub {
        "definition" => "textDocument/definition",
        "references" => "textDocument/references",
        "hover" => "textDocument/hover",
        "rename-preview" => "textDocument/rename",
        "symbols" => return symbols(env, rest),
        _ => return Err(Bad::Usage),
    };
    let [file, line, col, extra @ ..] = rest else {
        return Err(Bad::Usage);
    };
    let path = scoped(env, file)?;
    let document = json!({"uri": format!("file://{path}")});
    let position = json!({"line": zero_based(line)?, "character": zero_based(col)?});
    let params = match (sub, extra) {
        ("rename-preview", [name]) if !name.is_empty() => {
            json!({"textDocument": document, "position": position, "newName": name})
        }
        ("references", []) => json!({"textDocument": document, "position": position,
            "context": {"includeDeclaration": true}}),
        ("definition" | "hover", []) => json!({"textDocument": document, "position": position}),
        _ => return Err(Bad::Usage),
    };

    Ok(Query {
        method,
        params,
        file: path,
    })
}

fn symbols(env: &Env, rest: &[&str]) -> Result<Query, Bad> {
    let [file, tail @ ..] = rest else {
        return Err(Bad::Usage);
    };
    let path = scoped(env, file)?;
    let document = json!({"uri": format!("file://{path}")});
    let (method, params) = match tail {
        [] => (
            "textDocument/documentSymbol",
            json!({"textDocument": document}),
        ),
        ["--query", text] => ("workspace/symbol", json!({"query": text})),
        _ => return Err(Bad::Usage),
    };

    Ok(Query {
        method,
        params,
        file: path,
    })
}

/// A 1-based position as the wire's 0-based one.
fn zero_based(text: &str) -> Result<u64, Bad> {
    text.parse::<u64>()
        .ok()
        .and_then(|number| number.checked_sub(1))
        .ok_or_else(|| Bad::Position(text.to_owned()))
}

/// `absolute`, refused when the caller runs in a workspace and the file lies outside its folder: the daemon takes the path from any
/// opted-in workspace, so the caller's own workspace is checked here, where it is known.
fn scoped(env: &Env, file: &str) -> Result<String, Bad> {
    let path = absolute(env, file);
    let own = env
        .cwd
        .strip_prefix(&env.root)
        .ok()
        .and_then(|rel| rel.components().next())
        .map(|first| env.root.join(first));

    match own {
        Some(dir) => {
            let dir = std::fs::canonicalize(&dir).unwrap_or(dir);

            let at = std::path::Path::new(&path);
            let climbs = at
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir));

            if !climbs && at.starts_with(&dir) {
                Ok(path)
            } else {
                Err(Bad::Foreign(path))
            }
        }
        None => Ok(path),
    }
}

/// The absolute path of `file`, links resolved when it exists.
fn absolute(env: &Env, file: &str) -> String {
    let joined = env.cwd.join(file);

    std::fs::canonicalize(&joined)
        .unwrap_or(joined)
        .display()
        .to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[derive(Default)]
    struct Fake {
        seen: Mutex<Vec<(String, String)>>,
        reply: Option<(u16, String)>,
    }

    impl Server for Fake {
        fn post(&self, path: &str, body: &str) -> Option<(u16, String)> {
            self.seen
                .lock()
                .unwrap()
                .push((path.to_owned(), body.to_owned()));
            self.reply.clone()
        }

        fn get(&self, path: &str) -> Option<(u16, String)> {
            self.seen
                .lock()
                .unwrap()
                .push((path.to_owned(), String::new()));
            self.reply.clone()
        }
    }

    fn ask(words: &[&str], fake: &Fake) -> (Exit, String, String) {
        let env = Env {
            root: "/r".into(),
            cwd: "/r/ws/repo".into(),
            name: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            fake,
            words,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        (
            exit,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    fn ok(text: &str) -> Fake {
        Fake {
            reply: Some((200, text.to_owned())),
            ..Fake::default()
        }
    }

    #[rstest]
    #[case::definition(&["definition", "a.rs", "3", "5"], json!({"method": "textDocument/definition", "file": "/r/ws/repo/a.rs",
        "params": {"textDocument": {"uri": "file:///r/ws/repo/a.rs"}, "position": {"line": 2, "character": 4}}}))]
    #[case::references(&["references", "a.rs", "1", "1"], json!({"method": "textDocument/references", "file": "/r/ws/repo/a.rs",
        "params": {"textDocument": {"uri": "file:///r/ws/repo/a.rs"}, "position": {"line": 0, "character": 0},
        "context": {"includeDeclaration": true}}}))]
    #[case::rename(&["rename-preview", "a.rs", "2", "2", "better"], json!({"method": "textDocument/rename", "file": "/r/ws/repo/a.rs",
        "params": {"textDocument": {"uri": "file:///r/ws/repo/a.rs"}, "position": {"line": 1, "character": 1}, "newName": "better"}}))]
    #[case::outline(&["symbols", "a.rs"], json!({"method": "textDocument/documentSymbol", "file": "/r/ws/repo/a.rs",
        "params": {"textDocument": {"uri": "file:///r/ws/repo/a.rs"}}}))]
    #[case::search(&["symbols", "a.rs", "--query", "Host"], json!({"method": "workspace/symbol", "file": "/r/ws/repo/a.rs",
        "params": {"query": "Host"}}))]
    #[case::lang(&["hover", "--lang", "typescript", "a.ts", "9", "2"], json!({"method": "textDocument/hover", "lang": "typescript",
        "file": "/r/ws/repo/a.ts", "params": {"textDocument": {"uri": "file:///r/ws/repo/a.ts"},
        "position": {"line": 8, "character": 1}}}))]
    fn a_call_becomes_one_query(#[case] words: &[&str], #[case] want: Value) {
        let fake = ok("{\"state\":\"ready\"}");

        let (exit, out, _err) = ask(words, &fake);

        let seen = fake.seen.lock().unwrap();
        assert_eq!(exit, Exit::Code(0));
        assert_eq!(out, "{\"state\":\"ready\"}\n");
        assert_eq!(seen[0].0, "/lsp/query");
        assert_eq!(serde_json::from_str::<Value>(&seen[0].1).unwrap(), want);
    }

    #[rstest]
    #[case::nothing(&[])]
    #[case::unknown(&["dance", "a.rs"])]
    #[case::no_position(&["hover", "a.rs"])]
    #[case::zero(&["hover", "a.rs", "0", "1"])]
    #[case::not_a_number(&["hover", "a.rs", "x", "1"])]
    #[case::rename_without_name(&["rename-preview", "a.rs", "1", "1"])]
    #[case::extra(&["definition", "a.rs", "1", "1", "more"])]
    #[case::dangling_lang(&["status", "--lang"])]
    #[case::other_workspace(&["hover", "/r/ws2/repo/a.rs", "1", "1"])]
    #[case::climbing_out(&["symbols", "../../ws2/repo/a.rs"])]
    #[case::diagnostics_elsewhere(&["diagnostics", "/home/u/a.rs"])]
    fn a_bad_call_asks_nothing(#[case] words: &[&str]) {
        let fake = ok("{}");

        let (exit, out, err) = ask(words, &fake);

        assert_eq!(exit, Exit::Code(1));
        assert_eq!(out, "");
        assert!(err.starts_with("overbridge: "), "{err}");
        assert!(fake.seen.lock().unwrap().is_empty());
    }

    #[rstest]
    #[case::now(&["diagnostics", "a.rs"], json!({"file": "/r/ws/repo/a.rs", "waitMs": 0}))]
    #[case::waiting(&["diagnostics", "a.rs", "--wait", "300"], json!({"file": "/r/ws/repo/a.rs", "waitMs": 300}))]
    fn diagnostics_post_the_file_and_the_wait(#[case] words: &[&str], #[case] want: Value) {
        let fake = ok("{\"state\":\"ready\"}");

        let (exit, _out, _err) = ask(words, &fake);

        let seen = fake.seen.lock().unwrap();
        assert_eq!(exit, Exit::Code(0));
        assert_eq!(seen[0].0, "/lsp/diagnostics");
        assert_eq!(serde_json::from_str::<Value>(&seen[0].1).unwrap(), want);
    }

    #[test]
    fn a_bad_wait_asks_nothing() {
        let fake = ok("{}");

        let (exit, _out, _err) = ask(&["diagnostics", "a.rs", "--wait", "soon"], &fake);

        assert_eq!(exit, Exit::Code(1));
        assert!(fake.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn status_reads_the_status_route() {
        let fake = ok("{\"servers\":[]}");

        let (exit, out, _err) = ask(&["status"], &fake);

        assert_eq!((exit, out.as_str()), (Exit::Code(0), "{\"servers\":[]}\n"));
        assert_eq!(fake.seen.lock().unwrap()[0].0, "/lsp/status");
    }

    #[test]
    fn a_refusal_or_a_silent_daemon_fails_with_its_words() {
        let refused = Fake {
            reply: Some((403, "{\"error\":\"iceboxed\"}".into())),
            ..Fake::default()
        };

        let (exit, out, err) = ask(&["symbols", "a.rs"], &refused);
        assert_eq!((exit, out.as_str()), (Exit::Code(1), ""));
        assert_eq!(
            err,
            "overbridge: language server host answered 403: {\"error\":\"iceboxed\"}\n"
        );

        let (exit, _out, err) = ask(&["status"], &Fake::default());
        assert_eq!(exit, Exit::Code(1));
        assert_eq!(err, "overbridge: the overbridge daemon does not answer\n");
    }
}
