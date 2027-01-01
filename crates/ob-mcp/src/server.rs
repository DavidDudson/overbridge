use std::collections::BTreeSet;
use std::fmt;
use std::sync::atomic::AtomicBool;

use crate::args::{Kind, Param, describe_param, failure_text, soft_failure, to_argv};
use crate::js;
use crate::json::{Json, insert_pair};
use crate::table::{Spec, Table};

/// Answered when the client names none.
pub const PROTOCOL_VERSION: &str = "2024-11-05";

/// Longer replies are cut with a note, so one call cannot flood the context.
pub const MAX_REPLY: usize = 30_000;

/// Claude's tool names are `mcp__overbridge__<tool>`.
pub const SERVER_NAME: &str = "overbridge";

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Runs the CLI with `argv`, in a child process or in this one.
pub trait Exec: Send + Sync + fmt::Debug {
    fn run(&self, argv: &[String]) -> Ran;

    /// `run`, given up once `stop` is set. One that cannot give up runs to its end.
    fn run_until(&self, argv: &[String], _stop: &AtomicBool) -> Ran {
        self.run(argv)
    }

    fn delivered(&self, _receipt: &str) {}
}

/// Saves a reply too long to send whole, and says where.
pub trait Spill: Send + Sync + fmt::Debug {
    fn save(&self, tool: &str, text: &str) -> Option<String>;
}

#[derive(Debug, Clone, PartialEq)]
/// `id` is none for a notification.
pub struct Request {
    pub id: Option<Json>,
    pub method: Option<String>,
    pub params: Option<Json>,
}

impl Request {
    /// None when not an object; an `id` that is no string or number reads as null.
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

fn looks_json(text: &str) -> bool {
    text.starts_with(['[', '{'])
}

/// A JSON reply is compacted; anything else trimmed.
fn normalize(stdout: &str) -> String {
    let text = js::trim(stdout);

    if !looks_json(text) {
        return String::from(text);
    }

    Json::parse(text).map_or_else(|_| String::from(text), |value| value.stringify())
}

/// Cuts at `MAX_REPLY` with a note; `save` is asked for a place holding the whole reply.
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
        Kind::Words => vec![
            (String::from("type"), Json::from("array")),
            (
                String::from("items"),
                Json::object([("type", Json::from("string"))]),
            ),
        ],
    };

    pairs.push((String::from("description"), description));

    Json::Obj(pairs)
}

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

#[derive(Debug, Default)]
pub struct Until<'call> {
    pub stop: Option<&'call AtomicBool>,
    pub receipt: Option<String>,
}

#[derive(Debug)]
pub struct Server {
    table: Table,
    exec: Box<dyn Exec>,
    spill: Box<dyn Spill>,
    withheld: Withheld,
}

/// The tools to leave out of a workspace's listing, read on each `tools/list`. A call is still served.
pub type Withheld = fn() -> BTreeSet<&'static str>;

impl Server {
    #[must_use]
    pub fn new(table: Table, exec: Box<dyn Exec>, spill: Box<dyn Spill>) -> Self {
        Self {
            table,
            exec,
            spill,
            withheld: BTreeSet::new,
        }
    }

    #[must_use]
    pub fn withholding(self, withheld: Withheld) -> Self {
        Self { withheld, ..self }
    }

    pub fn tools_for(&self, who: Who) -> impl Iterator<Item = &Spec> {
        self.table
            .tools
            .iter()
            .filter(move |string| string.allowed_for(who))
    }

    /// A bad argument or failing command is a tool error, never a protocol error.
    #[must_use]
    pub fn call(&self, who: Who, name: &str, given: &Json) -> Json {
        self.call_until(who, name, given, &mut Until::default())
    }

    pub fn delivered(&self, receipt: &str) {
        self.exec.delivered(receipt);
    }

    fn call_until(&self, who: Who, name: &str, given: &Json, until: &mut Until<'_>) -> Json {
        let Some(spec) = self.tools_for(who).find(|item| item.tool == name) else {
            let names: Vec<&str> = self.tools_for(who).map(|item| item.tool.as_str()).collect();

            return text_result(
                format!("unknown tool {name} for {who}; tools: {}", names.join(", ")),
                true,
            );
        };

        let mut argv = match to_argv(&self.table, spec, given) {
            Ok(argv) => argv,
            Err(why) => return text_result(format!("{name}: {why}"), true),
        };

        if spec.defers_read {
            argv.push(String::from("--defer-read"));
        }

        let ran = until.stop.map_or_else(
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

        if spec.defers_read {
            until.receipt = js::trim(&ran.stderr).lines().last().map(String::from);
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

    /// Whether `req` can change which tools are listed: a checkout can bring a provider into the workspace.
    #[must_use]
    pub fn relists(&self, who: Who, req: &Request) -> bool {
        let name = req
            .params
            .as_ref()
            .and_then(|params| params.get("name"))
            .and_then(Json::as_str);

        who == Who::Workspace
            && req.method.as_deref() == Some("tools/call")
            && name == Some("checkout")
    }

    #[must_use]
    /// None for a notification.
    pub fn handle(&self, who: Who, req: &Request) -> Option<Json> {
        self.handle_until(who, req, &mut Until::default())
    }

    /// `handle`, with the call given up once `stop` is set.
    #[must_use]
    pub fn handle_until(&self, who: Who, req: &Request, until: &mut Until<'_>) -> Option<Json> {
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
                        Json::object([(
                            "tools",
                            Json::object([("listChanged", Json::Bool(true))]),
                        )]),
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
                let withheld = match who {
                    Who::Workspace => (self.withheld)(),
                    Who::Orchestrator => BTreeSet::new(),
                };
                let tools = self
                    .tools_for(who)
                    .filter(|spec| !withheld.contains(spec.tool.as_str()))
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
                        reply(id, "result", self.call_until(who, name, &args, until))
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
