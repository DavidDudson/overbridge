//! The server: which tools a caller sees, one request to one reply, and one tool call run through an `Exec`.
//! Mirrors `handle`, `call` and `definition` in `src/mcp.ts`.

use std::fmt;
use std::sync::atomic::AtomicBool;

use crate::args::{Kind, Param, describe_param, failure_text, soft_failure, to_argv};
use crate::js;
use crate::json::{Json, insert_pair};
use crate::table::{Spec, Table};

/// The MCP protocol version answered when the client names none.
pub const PROTOCOL_VERSION: &str = "2024-11-05";

/// Longest reply sent back to the model; the rest is cut with a note, so one call cannot flood the context.
pub const MAX_REPLY: usize = 30_000;

/// The server's name, so Claude's tool names are `mcp__overbridge__<tool>`.
pub const SERVER_NAME: &str = "overbridge";

/// Which kind of caller a server process serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Workspace,
    Orchestrator,
}

impl fmt::Display for Who {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Workspace => "workspace",
            Self::Orchestrator => "orchestrator",
        })
    }
}

/// What a CLI run left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Runs the overbridge CLI with `argv`, in a child process or in this one.
pub trait Exec: Send + Sync + fmt::Debug {
    fn run(&self, argv: &[String]) -> Ran;

    /// `run`, given up once `stop` is set. One that cannot give up runs to its end.
    fn run_until(&self, argv: &[String], _stop: &AtomicBool) -> Ran {
        self.run(argv)
    }
}

/// Saves a reply that is too long to send whole, and says where.
pub trait Spill: Send + Sync + fmt::Debug {
    fn save(&self, tool: &str, text: &str) -> Option<String>;
}

/// One JSON-RPC request. `id` is none for a notification.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: Option<Json>,
    pub method: Option<String>,
    pub params: Option<Json>,
}

impl Request {
    /// Read a request from a JSON value: none when it is no object. An `id` that is no string or number reads as null.
    pub fn from_json(value: &Json) -> Option<Self> {
        if !value.is_object() {
            return None;
        }

        let id = match value.get("id") {
            None => None,
            Some(index @ (Json::Str(_) | Json::Num(_))) => Some(index.clone()),
            Some(_) => Some(Json::Null),
        };

        Some(Self {
            id,
            method: value.get("method").and_then(Json::as_str).map(String::from),
            params: value.get("params").filter(|path| path.is_object()).cloned(),
        })
    }

    /// Read one line of input: none when it is no JSON object.
    #[must_use]
    pub fn parse_line(line: &str) -> Option<Self> {
        Json::parse(line)
            .ok()
            .and_then(|value| Self::from_json(&value))
    }
}

fn reply(id: Json, key: &str, body: Json) -> Json {
    Json::object([("jsonrpc", Json::from("2.0")), ("id", id), (key, body)])
}

fn failure(id: Json, code: f64, message: &str) -> Json {
    reply(
        id,
        "error",
        Json::object([("code", Json::Num(code)), ("message", Json::from(message))]),
    )
}

/// The reply to a line that was no JSON object.
#[must_use]
pub fn parse_error() -> Json {
    failure(Json::Null, -32700.0, "parse error")
}

fn text_result(text: impl Into<String>, is_error: bool) -> Json {
    let content = Json::object([("type", Json::from("text")), ("text", Json::text(text))]);

    Json::object([
        ("content", Json::Arr(vec![content])),
        ("isError", Json::Bool(is_error)),
    ])
}

/// Whether text starts like a JSON document.
fn looks_json(text: &str) -> bool {
    text.starts_with(['[', '{'])
}

/// A JSON reply compacted; anything else trimmed.
fn normalize(stdout: &str) -> String {
    let text = js::trim(stdout);

    if !looks_json(text) {
        return String::from(text);
    }

    Json::parse(text).map_or_else(|_| String::from(text), |value| value.stringify())
}

/// `out` cut at `MAX_REPLY` with a note; `save` is asked for a place holding the whole reply.
fn cut(out: &str, save: impl FnOnce() -> Option<String>) -> String {
    let len = js::utf16_len(out);

    if len <= MAX_REPLY {
        return String::from(out);
    }

    let whole = save().map_or_else(String::new, |at| format!("; the whole reply is in {at}"));

    format!(
        "{}\n[cut: {} more characters{whole}]",
        js::utf16_prefix(out, MAX_REPLY),
        len.saturating_sub(MAX_REPLY)
    )
}

fn word_schema() -> Json {
    Json::object([(
        "anyOf",
        Json::Arr(vec![
            Json::object([("type", Json::from("string"))]),
            Json::object([("type", Json::from("number"))]),
        ]),
    )])
}

fn property(table: &Table, path: Param<'_>) -> Json {
    let description = Json::text(describe_param(table, path));
    let word_choice = || match word_schema() {
        Json::Obj(pairs) => pairs,
        Json::Null | Json::Bool(_) | Json::Num(_) | Json::Str(_) | Json::Arr(_) => Vec::new(),
    };

    let mut pairs = match path.kind() {
        Kind::Boolean => vec![(String::from("type"), Json::from("boolean"))],
        Kind::Number | Kind::Id => word_choice(),
        Kind::List => vec![(
            String::from("anyOf"),
            Json::Arr(vec![
                Json::object([("type", Json::from("array")), ("items", word_schema())]),
                Json::object([("type", Json::from("string"))]),
                Json::object([("type", Json::from("number"))]),
            ]),
        )],
        Kind::String => vec![(String::from("type"), Json::from("string"))],
    };

    pairs.push((String::from("description"), description));

    Json::Obj(pairs)
}

/// The MCP tool definition of `s`.
#[must_use]
pub fn definition(table: &Table, string: &Spec) -> Json {
    let mut properties = Vec::new();
    let mut required = Vec::new();

    for path in &string.positionals {
        insert_pair(
            &mut properties,
            path.name.clone(),
            property(table, Param::Positional(path)),
        );

        if path.required {
            required.push(Json::text(path.name.clone()));
        }
    }

    for formatter in &string.flags {
        insert_pair(
            &mut properties,
            formatter.name.clone(),
            property(table, Param::Flag(formatter)),
        );
    }

    if string.json {
        insert_pair(
            &mut properties,
            String::from("json"),
            Json::object([
                ("type", Json::from("boolean")),
                (
                    "description",
                    Json::from("Accepted and ignored: this tool always answers in JSON"),
                ),
            ]),
        );
    }

    Json::object([
        ("name", Json::text(string.tool.clone())),
        ("description", Json::text(string.description.clone())),
        (
            "inputSchema",
            Json::object([
                ("type", Json::from("object")),
                ("properties", Json::Obj(properties)),
                ("required", Json::Arr(required)),
                ("additionalProperties", Json::Bool(false)),
            ]),
        ),
        (
            "annotations",
            Json::object([("readOnlyHint", Json::Bool(string.read_only))]),
        ),
    ])
}

/// The tool server: a table, and what runs a call.
#[derive(Debug)]
pub struct Server {
    table: Table,
    exec: Box<dyn Exec>,
    spill: Box<dyn Spill>,
}

impl Server {
    #[must_use]
    pub fn new(table: Table, exec: Box<dyn Exec>, spill: Box<dyn Spill>) -> Self {
        Self { table, exec, spill }
    }

    /// The tools `who` may call.
    pub fn tools_for(&self, who: Who) -> impl Iterator<Item = &Spec> {
        self.table
            .tools
            .iter()
            .filter(move |string| string.allowed_for(who))
    }

    /// Run one tool call. A bad argument or a failing command comes back as a tool error the model can read, never a protocol error.
    #[must_use]
    pub fn call(&self, who: Who, name: &str, given: &Json) -> Json {
        self.call_until(who, name, given, None)
    }

    fn call_until(&self, who: Who, name: &str, given: &Json, stop: Option<&AtomicBool>) -> Json {
        let Some(spec) = self.tools_for(who).find(|item| item.tool == name) else {
            let names: Vec<&str> = self.tools_for(who).map(|item| item.tool.as_str()).collect();

            return text_result(
                format!("unknown tool {name} for {who}; tools: {}", names.join(", ")),
                true,
            );
        };

        let argv = match to_argv(&self.table, spec, given) {
            Ok(argv) => argv,
            Err(why) => return text_result(format!("{name}: {why}"), true),
        };

        let ran = stop.map_or_else(
            || self.exec.run(&argv),
            |stop| self.exec.run_until(&argv, stop),
        );

        if ran.code != 0 {
            let err = js::trim(&ran.stderr);
            let shown = normalize(if err.is_empty() { &ran.stdout } else { err });
            let text = if shown.is_empty() {
                format!("exit {}", ran.code)
            } else {
                cut(&shown, || None)
            };

            return soft_failure(spec, &text).map_or_else(
                || text_result(failure_text(&self.table, spec, &text), true),
                |soft| text_result(soft, false),
            );
        }

        let out = cut(&normalize(&ran.stdout), || {
            self.spill.save(&spec.tool, js::trim(&ran.stdout))
        });

        text_result(
            if out.is_empty() {
                String::from("ok")
            } else {
                out
            },
            false,
        )
    }

    /// Whether `req` calls a tool that may be stopped midway.
    #[must_use]
    pub fn cancellable(&self, who: Who, req: &Request) -> bool {
        let name = req
            .params
            .as_ref()
            .and_then(|params| params.get("name"))
            .and_then(Json::as_str);

        req.method.as_deref() == Some("tools/call")
            && self
                .tools_for(who)
                .any(|spec| spec.cancellable && Some(spec.tool.as_str()) == name)
    }

    /// The reply to one request, or none for a notification.
    #[must_use]
    pub fn handle(&self, who: Who, req: &Request) -> Option<Json> {
        self.handle_until(who, req, None)
    }

    /// `handle`, with the call given up once `stop` is set.
    #[must_use]
    pub fn handle_until(&self, who: Who, req: &Request, stop: Option<&AtomicBool>) -> Option<Json> {
        let id = req.id.clone()?;

        Some(match req.method.as_deref() {
            Some("initialize") => {
                let asked = req
                    .params
                    .as_ref()
                    .and_then(|path| path.get("protocolVersion"))
                    .and_then(Json::as_str);
                let result = Json::object([
                    (
                        "protocolVersion",
                        Json::from(asked.unwrap_or(PROTOCOL_VERSION)),
                    ),
                    (
                        "capabilities",
                        Json::object([("tools", Json::Obj(Vec::new()))]),
                    ),
                    (
                        "serverInfo",
                        Json::object([
                            ("name", Json::from(SERVER_NAME)),
                            ("version", Json::from("1")),
                        ]),
                    ),
                ]);

                reply(id, "result", result)
            }
            Some("ping") => reply(id, "result", Json::Obj(Vec::new())),
            Some("tools/list") => {
                let tools = self
                    .tools_for(who)
                    .map(|string| definition(&self.table, string))
                    .collect();

                reply(id, "result", Json::object([("tools", Json::Arr(tools))]))
            }
            Some("tools/call") => {
                let params = req.params.as_ref();
                let name = params
                    .and_then(|path| path.get("name"))
                    .and_then(Json::as_str);
                let args = match params.and_then(|path| path.get("arguments")) {
                    None | Some(Json::Null) => Some(Json::Obj(Vec::new())),
                    Some(arg) if arg.is_object() => Some(arg.clone()),
                    Some(_) => None,
                };

                match (name, args) {
                    (Some(name), Some(args)) => {
                        reply(id, "result", self.call_until(who, name, &args, stop))
                    }
                    _ => failure(
                        id,
                        -32602.0,
                        "tools/call needs a name and an arguments object",
                    ),
                }
            }
            other => failure(
                id,
                -32601.0,
                &format!("method not found: {}", other.unwrap_or("undefined")),
            ),
        })
    }
}
