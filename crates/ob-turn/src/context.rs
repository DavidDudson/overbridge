//! Where a turn's context growth came from, read from Claude's transcript. Port of `src/context-track.ts`.
//!
//! Context size is what the model read for a call (fresh, cached and cache-written input). A tool call has a `before` (the
//! size of the call that asked for it) and an `after` (the size of the next call, which has its result), and `added`: the
//! growth between them minus the model's own output and the loads, shared out by result size when calls ran in parallel.
//! A load is context the harness pulled in beside a result. Its size is an estimate from its text.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::js::{head16, len16, num, num_field, obj_field, str_field, tail16};

/// The most calls and loads one record keeps.
pub const MAX_CALLS: usize = 400;
pub const MAX_LOADS: usize = 100;
const MAX_SRC: usize = 160;

/// Tools whose result a nested memory file arrives beside: the ones that touch a path.
const FILE_TOOLS: [&str; 7] = [
    "Read",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "Glob",
    "Grep",
];

/// What a load is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadKind {
    Memory,
    Nested,
    Skills,
    Mcp,
    Agents,
    Hook,
    Session,
}

impl LoadKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Memory => "memory",
            Self::Nested => "nested",
            Self::Skills => "skills",
            Self::Mcp => "mcp",
            Self::Agents => "agents",
            Self::Hook => "hook",
            Self::Session => "session",
        }
    }
}

/// One tool call's place in the context.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextCall {
    pub id: String,
    pub tool: Option<String>,
    pub before: f64,
    pub after: Option<f64>,
    pub added: Option<f64>,
}

/// Context a harness addition put in, with the source it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextLoad {
    pub kind: LoadKind,
    pub src: String,
    pub tokens: f64,
    pub call: Option<String>,
}

/// What one turn's transcript lines did to the context.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnContext {
    pub start: Option<f64>,
    pub end: f64,
    pub added: Option<f64>,
    pub calls: Vec<ContextCall>,
    pub loads: Vec<ContextLoad>,
}

impl TurnContext {
    pub fn to_json(&self) -> Value {
        let calls = self.calls.iter().map(|c| {
            let mut o = Map::new();
            o.insert("id".to_owned(), Value::from(c.id.as_str()));
            o.insert("before".to_owned(), num(c.before));

            if let Some(t) = &c.tool {
                o.insert("tool".to_owned(), Value::from(t.as_str()));
            }

            for (key, v) in [("after", c.after), ("added", c.added)] {
                if let Some(v) = v {
                    o.insert(key.to_owned(), num(v));
                }
            }

            Value::Object(o)
        });
        let loads = self.loads.iter().map(|l| {
            let mut o = Map::new();
            o.insert("kind".to_owned(), Value::from(l.kind.as_str()));
            o.insert("src".to_owned(), Value::from(l.src.as_str()));
            o.insert("tokens".to_owned(), num(l.tokens));

            if let Some(c) = &l.call {
                o.insert("call".to_owned(), Value::from(c.as_str()));
            }

            Value::Object(o)
        });
        let mut o = Map::new();
        o.insert("end".to_owned(), num(self.end));
        o.insert("calls".to_owned(), Value::Array(calls.collect()));
        o.insert("loads".to_owned(), Value::Array(loads.collect()));

        for (key, v) in [("start", self.start), ("added", self.added)] {
            if let Some(v) = v {
                o.insert(key.to_owned(), num(v));
            }
        }

        Value::Object(o)
    }
}

/// Characters as an approximate token count (about 3.5 characters a token, rounded up).
pub fn estimate_tokens(chars: usize) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a character count is far below 2^53"
    )]
    let chars = chars as f64;

    (chars / 3.5).ceil()
}

#[derive(Default)]
struct Msg {
    ctx: f64,
    out: f64,
    tools: Vec<(String, String)>,
    results: HashMap<String, usize>,
    saw_result: bool,
    loads: Vec<Load>,
    early: Vec<Load>,
}

#[derive(Clone)]
struct Load {
    kind: LoadKind,
    src: String,
    tokens: f64,
}

/// `sizeOf`: a string's length, else the length of its JSON text.
fn size_of(v: Option<&Value>) -> usize {
    match v {
        None => 0,
        Some(Value::String(s)) => len16(s),
        Some(other) => len16(&other.to_string()),
    }
}

fn shorten(path: &str, home: Option<&str>) -> String {
    let p = match home.filter(|h| !h.is_empty()).and_then(|h| {
        path.strip_prefix(h)
            .and_then(|rest| rest.strip_prefix('/'))
            .map(|rest| (h, rest))
    }) {
        Some((_, rest)) => format!("~/{rest}"),
        None => path.to_owned(),
    };

    if len16(&p) > MAX_SRC {
        format!("…{}", tail16(&p, MAX_SRC))
    } else {
        p
    }
}

fn make(kind: LoadKind, src: String, chars: usize) -> Load {
    Load {
        kind,
        src,
        tokens: estimate_tokens(chars),
    }
}

/// The loads one attachment line stands for; none for the kinds that are not context additions.
fn loads_of(att: &Map<String, Value>, home: Option<&str>) -> Vec<Load> {
    match str_field(att, "type") {
        Some("instructions") => {
            att.get("files")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |files| {
                    files
                        .iter()
                        .filter_map(Value::as_object)
                        .filter_map(|f| {
                            str_field(f, "path").map(|p| {
                                make(
                                    LoadKind::Memory,
                                    shorten(p, home),
                                    size_of(f.get("content")),
                                )
                            })
                        })
                        .collect()
                })
        }
        Some("nested_memory") => {
            let body = match att.get("content") {
                Some(Value::Object(c)) => c.get("content"),
                other => other,
            };

            str_field(att, "path")
                .map(|p| make(LoadKind::Nested, shorten(p, home), size_of(body)))
                .into_iter()
                .collect()
        }
        Some("skill_listing") => vec![make(
            LoadKind::Skills,
            "skill listing".to_owned(),
            size_of(att.get("content")),
        )],
        Some("mcp_instructions_delta") => vec![make(
            LoadKind::Mcp,
            "mcp instructions".to_owned(),
            len16(&Value::Object(att.clone()).to_string()),
        )],
        Some("agent_listing_delta") => vec![make(
            LoadKind::Agents,
            "agent listing".to_owned(),
            len16(&Value::Object(att.clone()).to_string()),
        )],
        Some("session_context") => vec![make(
            LoadKind::Session,
            "session context".to_owned(),
            size_of(att.get("context")),
        )],
        Some("hook_additional_context") => {
            let name =
                str_field(att, "hookName").map_or_else(|| "context".to_owned(), |n| head16(n, 40));

            vec![make(
                LoadKind::Hook,
                format!("hook {name}"),
                size_of(att.get("content")),
            )]
        }
        _ => Vec::new(),
    }
}

fn tools_of(message: &Map<String, Value>) -> Vec<(String, String)> {
    message
        .get("content")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |blocks| {
            blocks
                .iter()
                .filter_map(Value::as_object)
                .filter(|b| str_field(b, "type") == Some("tool_use"))
                .filter_map(|b| {
                    str_field(b, "id")
                        .map(|id| (id.to_owned(), str_field(b, "name").unwrap_or("").to_owned()))
                })
                .collect()
        })
}

/// Add `tools` to `into`, skipping ids `into` already held before the call (two equal ids inside `tools` both stay).
fn join_tools(into: &mut Vec<(String, String)>, tools: Vec<(String, String)>) {
    let fresh: Vec<_> = tools
        .into_iter()
        .filter(|(id, _)| !into.iter().any(|(x, _)| x == id))
        .collect();
    into.extend(fresh);
}

const KINDS: [&str; 3] = [
    "\"type\":\"assistant\"",
    "\"type\":\"user\"",
    "\"type\":\"attachment\"",
];

/// Fold transcript text (JSONL) into one turn's context. A streamed message is written several times with the same id,
/// so the last usage per id counts and its tool calls are joined. Subagent lines, synthetic messages and messages with no
/// usage (the REPL's own) are not calls of their own: a tool call they carry belongs to the call before. `None` when
/// the text has no main-thread call. `prev` is the context size the previous turn ended on; `home` is shortened to `~`.
pub fn parse_context(text: &str, prev: Option<f64>, home: Option<&str>) -> Option<TurnContext> {
    let mut msgs: Vec<Msg> = Vec::new();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let mut free: Vec<Load> = Vec::new();

    for line in text.split('\n') {
        if !KINDS.iter().any(|k| line.contains(k)) {
            continue;
        }

        let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(line) else {
            continue;
        };

        if raw.get("isSidechain") == Some(&Value::Bool(true)) {
            continue;
        }

        match str_field(&raw, "type") {
            Some("assistant") => {
                let Some(message) = obj_field(&raw, "message") else {
                    continue;
                };
                let Some(usage) = obj_field(message, "usage") else {
                    continue;
                };

                if str_field(message, "model") == Some("<synthetic>") {
                    continue;
                }

                let get = |k: &str| num_field(usage, k).unwrap_or(0.0);
                let ctx = get("input_tokens")
                    + get("cache_creation_input_tokens")
                    + get("cache_read_input_tokens");
                let tools = tools_of(message);

                // no usage: the call's own bookkeeping line, whose tools belong to the message before it
                if ctx == 0.0 {
                    if let Some(last) = msgs.last_mut() {
                        join_tools(&mut last.tools, tools);
                    }
                    continue;
                }

                let id = str_field(message, "id");
                let at = if let Some(&at) = id.and_then(|i| by_id.get(i)) {
                    at
                } else {
                    msgs.push(Msg::default());

                    if let Some(i) = id {
                        by_id.insert(i.to_owned(), msgs.len() - 1);
                    }

                    msgs.len() - 1
                };

                if let Some(msg) = msgs.get_mut(at) {
                    msg.ctx = ctx;
                    msg.out = get("output_tokens");
                    join_tools(&mut msg.tools, tools);
                }
            }
            Some("user") => {
                let results: Vec<&Map<String, Value>> = obj_field(&raw, "message")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                    .map_or_else(Vec::new, |c| {
                        c.iter()
                            .filter_map(Value::as_object)
                            .filter(|b| str_field(b, "type") == Some("tool_result"))
                            .collect()
                    });

                let Some(last) = msgs.last_mut() else {
                    continue;
                };

                if results.is_empty() {
                    last.saw_result = false;
                } else {
                    last.saw_result = true;

                    for r in results {
                        if let Some(id) = str_field(r, "tool_use_id") {
                            last.results
                                .insert(id.to_owned(), size_of(r.get("content")));
                        }
                    }
                }
            }
            _ => {
                let loads =
                    obj_field(&raw, "attachment").map_or_else(Vec::new, |a| loads_of(a, home));

                match msgs.last_mut() {
                    Some(last) if last.saw_result => last.loads.extend(loads),
                    Some(last) => last.early.extend(loads),
                    None => free.extend(loads),
                }
            }
        }
    }

    summarize(&msgs, free, prev)
}

/// The turn's calls and loads from the messages folded so far.
fn summarize(msgs: &[Msg], free: Vec<Load>, prev: Option<f64>) -> Option<TurnContext> {
    let end = msgs.last().map(|m| m.ctx + m.out)?;
    let mut calls: Vec<ContextCall> = Vec::new();
    let mut loads: Vec<ContextLoad> = free
        .into_iter()
        .map(|l| ContextLoad {
            kind: l.kind,
            src: l.src,
            tokens: l.tokens,
            call: None,
        })
        .collect();

    for (i, m) in msgs.iter().enumerate() {
        let next = msgs.get(i + 1);
        let grown = next.map(|n| n.ctx - m.ctx - m.out);
        let target = m
            .tools
            .iter()
            .find(|(_, name)| FILE_TOOLS.contains(&name.as_str()))
            .or_else(|| m.tools.first());
        let loaded: f64 = m.loads.iter().chain(&m.early).map(|l| l.tokens).sum();

        for l in &m.loads {
            loads.push(ContextLoad {
                kind: l.kind,
                src: l.src.clone(),
                tokens: l.tokens,
                call: target.map(|(id, _)| id.clone()),
            });
        }

        for l in &m.early {
            loads.push(ContextLoad {
                kind: l.kind,
                src: l.src.clone(),
                tokens: l.tokens,
                call: None,
            });
        }

        if m.tools.is_empty() {
            continue;
        }

        #[expect(
            clippy::cast_precision_loss,
            reason = "a result size is far below 2^53"
        )]
        let weights: Vec<f64> = m
            .tools
            .iter()
            .map(|(id, _)| m.results.get(id).copied().unwrap_or(0) as f64)
            .collect();
        let total: f64 = weights.iter().sum();
        let result = grown.map(|g| (g - loaded).max(0.0));

        #[expect(clippy::cast_precision_loss, reason = "a tool count is tiny")]
        let n_tools = m.tools.len() as f64;

        for ((id, name), w) in m.tools.iter().zip(&weights) {
            calls.push(ContextCall {
                id: id.clone(),
                tool: (!name.is_empty()).then(|| name.clone()),
                before: m.ctx,
                after: next.map(|n| n.ctx),
                added: result.map(|r| {
                    if total > 0.0 {
                        (r * w) / total
                    } else {
                        r / n_tools
                    }
                    .round()
                }),
            });
        }
    }

    calls.truncate(MAX_CALLS);
    loads.truncate(MAX_LOADS);

    Some(TurnContext {
        start: prev,
        end,
        added: prev.map(|p| end - p),
        calls,
        loads,
    })
}
