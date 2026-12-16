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
    #[must_use]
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
    #[must_use]
    pub fn to_json(&self) -> Value {
        let calls = self.calls.iter().map(|ch| {
            let mut opts = Map::new();
            opts.insert("id".to_owned(), Value::from(ch.id.as_str()));
            opts.insert("before".to_owned(), num(ch.before));

            if let Some(text) = &ch.tool {
                opts.insert("tool".to_owned(), Value::from(text.as_str()));
            }

            put_opt(&mut opts, "after", ch.after);
            put_opt(&mut opts, "added", ch.added);

            Value::Object(opts)
        });
        let loads = self.loads.iter().map(|line| {
            let mut opts = Map::new();
            opts.insert("kind".to_owned(), Value::from(line.kind.as_str()));
            opts.insert("src".to_owned(), Value::from(line.src.as_str()));
            opts.insert("tokens".to_owned(), num(line.tokens));

            if let Some(ch) = &line.call {
                opts.insert("call".to_owned(), Value::from(ch.as_str()));
            }

            Value::Object(opts)
        });
        let mut opts = Map::new();
        opts.insert("end".to_owned(), num(self.end));
        opts.insert("calls".to_owned(), Value::Array(calls.collect()));
        opts.insert("loads".to_owned(), Value::Array(loads.collect()));

        for (key, value) in [("start", self.start), ("added", self.added)] {
            if let Some(value) = value {
                opts.insert(key.to_owned(), num(value));
            }
        }

        Value::Object(opts)
    }
}

fn put_opt(opts: &mut Map<String, Value>, key: &str, value: Option<f64>) {
    if let Some(value) = value {
        opts.insert(key.to_owned(), num(value));
    }
}

/// Characters as an approximate token count (about 3.5 characters a token, rounded up).
#[must_use]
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
fn size_of(value: Option<&Value>) -> usize {
    match value {
        None => 0,
        Some(Value::String(text)) => len16(text),
        Some(other) => len16(&other.to_string()),
    }
}

fn shorten(path: &str, home: Option<&str>) -> String {
    let part = match home.filter(|hunk| !hunk.is_empty()).and_then(|hunk| {
        path.strip_prefix(hunk)
            .and_then(|rest| rest.strip_prefix('/'))
            .map(|rest| (hunk, rest))
    }) {
        Some((_, rest)) => format!("~/{rest}"),
        None => path.to_owned(),
    };

    if len16(&part) > MAX_SRC {
        format!("…{}", tail16(&part, MAX_SRC))
    } else {
        part
    }
}

fn make(kind: LoadKind, src: String, chars: usize) -> Load {
    Load {
        kind,
        src,
        tokens: estimate_tokens(chars),
    }
}

fn memory_loads(att: &Map<String, Value>, home: Option<&str>) -> Vec<Load> {
    att.get("files")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |files| {
            files
                .iter()
                .filter_map(Value::as_object)
                .filter_map(|file| {
                    str_field(file, "path").map(|path| {
                        make(
                            LoadKind::Memory,
                            shorten(path, home),
                            size_of(file.get("content")),
                        )
                    })
                })
                .collect()
        })
}

/// The loads one attachment line stands for; none for the kinds that are not context additions.
fn loads_of(att: &Map<String, Value>, home: Option<&str>) -> Vec<Load> {
    match str_field(att, "type") {
        Some("instructions") => memory_loads(att, home),
        Some("nested_memory") => {
            let body = match att.get("content") {
                Some(Value::Object(ch)) => ch.get("content"),
                other => other,
            };

            str_field(att, "path")
                .map(|path| make(LoadKind::Nested, shorten(path, home), size_of(body)))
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
            let name = str_field(att, "hookName")
                .map_or_else(|| "context".to_owned(), |num| head16(num, 40));

            vec![make(
                LoadKind::Hook,
                format!("hook {name}"),
                size_of(att.get("content")),
            )]
        }
        _ => Vec::new(),
    }
}

/// One call's part of the context growth: by result size, or evenly when no result had a size.
fn share(growth: f64, weight: f64, total: f64, n_tools: f64) -> f64 {
    let part = if total > 0.0 {
        (growth * weight) / total
    } else {
        growth / n_tools
    };

    part.round()
}

fn tools_of(message: &Map<String, Value>) -> Vec<(String, String)> {
    message
        .get("content")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |blocks| {
            blocks
                .iter()
                .filter_map(Value::as_object)
                .filter(|right| str_field(right, "type") == Some("tool_use"))
                .filter_map(|right| {
                    str_field(right, "id").map(|id| {
                        (
                            id.to_owned(),
                            str_field(right, "name").unwrap_or("").to_owned(),
                        )
                    })
                })
                .collect()
        })
}

/// Add `tools` to `into`, skipping ids `into` already held before the call (two equal ids inside `tools` both stay).
fn join_tools(into: &mut Vec<(String, String)>, tools: Vec<(String, String)>) {
    let fresh: Vec<_> = tools
        .into_iter()
        .filter(|(id, _)| !into.iter().any(|(elem, _)| elem == id))
        .collect();
    into.extend(fresh);
}

const KINDS: [&str; 3] = [
    "\"type\":\"assistant\"",
    "\"type\":\"user\"",
    "\"type\":\"attachment\"",
];

/// Messages, ids and loads folded from transcript lines so far.
#[derive(Default)]
struct ContextFold {
    msgs: Vec<Msg>,
    by_id: HashMap<String, usize>,
    free: Vec<Load>,
}

impl ContextFold {
    fn assistant(&mut self, raw: &Map<String, Value>) {
        let Some(message) = obj_field(raw, "message") else {
            return;
        };
        let Some(usage) = obj_field(message, "usage") else {
            return;
        };

        if str_field(message, "model") == Some("<synthetic>") {
            return;
        }

        let get = |key: &str| num_field(usage, key).unwrap_or(0.0);
        let ctx = get("input_tokens")
            + get("cache_creation_input_tokens")
            + get("cache_read_input_tokens");
        let tools = tools_of(message);

        // no usage: the call's own bookkeeping line, whose tools belong to the message before it
        if ctx == 0.0 {
            if let Some(last) = self.msgs.last_mut() {
                join_tools(&mut last.tools, tools);
            }
            return;
        }

        let at = self.slot_of(str_field(message, "id"));

        if let Some(msg) = self.msgs.get_mut(at) {
            msg.ctx = ctx;
            msg.out = get("output_tokens");
            join_tools(&mut msg.tools, tools);
        }
    }

    /// The position of the message with this id, adding one when it is new.
    fn slot_of(&mut self, id: Option<&str>) -> usize {
        if let Some(&at) = id.and_then(|idx| self.by_id.get(idx)) {
            return at;
        }

        self.msgs.push(Msg::default());

        let at = self.msgs.len() - 1;

        if let Some(idx) = id {
            self.by_id.insert(idx.to_owned(), at);
        }

        at
    }

    fn user(&mut self, raw: &Map<String, Value>) {
        let results: Vec<&Map<String, Value>> = obj_field(raw, "message")
            .and_then(|found| found.get("content"))
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |ch| {
                ch.iter()
                    .filter_map(Value::as_object)
                    .filter(|right| str_field(right, "type") == Some("tool_result"))
                    .collect()
            });

        let Some(last) = self.msgs.last_mut() else {
            return;
        };

        last.saw_result = !results.is_empty();

        for rule in results {
            if let Some(id) = str_field(rule, "tool_use_id") {
                last.results
                    .insert(id.to_owned(), size_of(rule.get("content")));
            }
        }
    }

    fn attachment(&mut self, raw: &Map<String, Value>, home: Option<&str>) {
        let loads = obj_field(raw, "attachment").map_or_else(Vec::new, |arg| loads_of(arg, home));

        match self.msgs.last_mut() {
            Some(last) if last.saw_result => last.loads.extend(loads),
            Some(last) => last.early.extend(loads),
            None => self.free.extend(loads),
        }
    }
}

/// The main-thread line as an object, when it is one of the kinds that matter.
fn context_line(line: &str) -> Option<Map<String, Value>> {
    if !KINDS.iter().any(|key| line.contains(key)) {
        return None;
    }

    let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(line) else {
        return None;
    };

    if raw.get("isSidechain") == Some(&Value::Bool(true)) {
        return None;
    }

    Some(raw)
}

/// Fold transcript text (JSONL) into one turn's context.
///
/// A streamed message is written several times with the same id,
/// so the last usage per id counts and its tool calls are joined. Subagent lines, synthetic messages and messages with no
/// usage (the REPL's own) are not calls of their own: a tool call they carry belongs to the call before. `None` when
/// the text has no main-thread call. `prev` is the context size the previous turn ended on; `home` is shortened to `~`.
pub fn parse_context(text: &str, prev: Option<f64>, home: Option<&str>) -> Option<TurnContext> {
    let mut fold = ContextFold::default();

    for raw in text.split('\n').filter_map(context_line) {
        match str_field(&raw, "type") {
            Some("assistant") => fold.assistant(&raw),
            Some("user") => fold.user(&raw),
            _ => fold.attachment(&raw, home),
        }
    }

    summarize(&fold.msgs, fold.free, prev)
}

/// The turn's calls and loads from the messages folded so far.
fn summarize(msgs: &[Msg], free: Vec<Load>, prev: Option<f64>) -> Option<TurnContext> {
    let end = msgs.last().map(|found| found.ctx + found.out)?;
    let mut calls: Vec<ContextCall> = Vec::new();
    let mut loads: Vec<ContextLoad> = free
        .into_iter()
        .map(|line| ContextLoad {
            kind: line.kind,
            src: line.src,
            tokens: line.tokens,
            call: None,
        })
        .collect();

    for (idx, found) in msgs.iter().enumerate() {
        let next = msgs.get(idx + 1);
        let grown = next.map(|num| num.ctx - found.ctx - found.out);
        let target = found
            .tools
            .iter()
            .find(|(_, name)| FILE_TOOLS.contains(&name.as_str()))
            .or_else(|| found.tools.first());
        let loaded: f64 = found
            .loads
            .iter()
            .chain(&found.early)
            .map(|line| line.tokens)
            .sum();

        for line in &found.loads {
            loads.push(ContextLoad {
                kind: line.kind,
                src: line.src.clone(),
                tokens: line.tokens,
                call: target.map(|(id, _)| id.clone()),
            });
        }

        for line in &found.early {
            loads.push(ContextLoad {
                kind: line.kind,
                src: line.src.clone(),
                tokens: line.tokens,
                call: None,
            });
        }

        if found.tools.is_empty() {
            continue;
        }

        #[expect(
            clippy::cast_precision_loss,
            reason = "a result size is far below 2^53"
        )]
        let weights: Vec<f64> = found
            .tools
            .iter()
            .map(|(id, _)| found.results.get(id).copied().unwrap_or(0) as f64)
            .collect();
        let total: f64 = weights.iter().sum();
        let result = grown.map(|guard| (guard - loaded).max(0.0));

        #[expect(clippy::cast_precision_loss, reason = "a tool count is tiny")]
        let n_tools = found.tools.len() as f64;

        for ((id, name), word) in found.tools.iter().zip(&weights) {
            calls.push(ContextCall {
                id: id.clone(),
                tool: (!name.is_empty()).then(|| name.clone()),
                before: found.ctx,
                after: next.map(|num| num.ctx),
                added: result.map(|rule| share(rule, *word, total, n_tools)),
            });
        }
    }

    calls.truncate(MAX_CALLS);
    loads.truncate(MAX_LOADS);

    Some(TurnContext {
        start: prev,
        end,
        added: prev.map(|path| end - path),
        calls,
        loads,
    })
}
