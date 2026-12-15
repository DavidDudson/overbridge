//! `--by calls`: the tool calls of the history files, newest first (`src/recent-calls.ts`, the `calls` branch of `src/history-cli.ts`).

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::filter::Criteria;
use crate::num::num;
use crate::record::{ContextCall, Record};
use crate::report::{added_text, clock, pad_end, pad_start};
use crate::views::Tool;

/// A call with no end this long after it started was interrupted, not running.
const OPEN_MAX_MS: f64 = 600_000.0;

/// Newest calls the text lists; `--json` lists every one that matched.
pub const TEXT_LIMIT: usize = 200;

/// One tool call: what it was (never its text), how it ended and how long it took.
#[derive(Debug, Clone)]
pub struct Call {
    pub ws: String,
    pub tool: String,
    pub start: f64,
    pub end: Option<f64>,
    pub failed: bool,
    pub cls: Option<String>,
    pub label: Option<String>,
    pub id: String,
    pub turn: u32,
    pub pattern: Option<String>,
    pub out: Option<f64>,
    pub err: Option<f64>,
    pub fail: Option<String>,
    pub ctx: Option<ContextCall>,
}

impl Call {
    /// The call as `JSON.stringify` prints it: keys in the order the TypeScript object got them.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        let mut put = |k: &str, v: Value| {
            m.insert(k.to_owned(), v);
        };
        put("ws", Value::String(self.ws.clone()));
        put("tool", Value::String(self.tool.clone()));
        put("start", num(self.start));
        put("failed", Value::Bool(self.failed));
        put("id", Value::String(self.id.clone()));
        put("turn", num(f64::from(self.turn)));
        if let Some(v) = &self.cls {
            put("cls", Value::String(v.clone()));
        }
        if let Some(v) = &self.pattern {
            put("pattern", Value::String(v.clone()));
        }
        if let Some(v) = &self.label {
            put("label", Value::String(v.clone()));
        }
        if let Some(v) = self.end {
            put("end", num(v));
        }
        if let Some(v) = self.out {
            put("out", num(v));
        }
        if let Some(v) = self.err {
            put("err", num(v));
        }
        if let Some(v) = &self.fail {
            put("fail", Value::String(v.clone()));
        }
        if let Some(c) = &self.ctx {
            put("ctx", context_json(c));
        }
        Value::Object(m)
    }
}

fn context_json(c: &ContextCall) -> Value {
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(c.id.clone()));
    if let Some(t) = &c.tool {
        m.insert("tool".to_owned(), Value::String(t.clone()));
    }
    for (k, v) in [("before", c.before), ("after", c.after), ("added", c.added)] {
        if let Some(v) = v {
            m.insert(k.to_owned(), num(v));
        }
    }
    Value::Object(m)
}

/// The context each call was recorded with, by call id (the last record wins).
pub(crate) fn contexts(records: &[Record]) -> HashMap<&str, &ContextCall> {
    let mut out = HashMap::new();
    for r in records {
        if let Record::Context(c) = r {
            for call in &c.calls {
                out.insert(call.id.as_str(), call);
            }
        }
    }
    out
}

fn keep_tool(tool: Tool, name: &str) -> bool {
    match tool {
        Tool::All => true,
        Tool::Bash => name == "Bash",
        Tool::Repl => name == "REPL",
    }
}

/// Every call of `tool` in `all` (records already limited to the window), newest first. A call still open shows only when young.
#[must_use]
pub fn recent_calls(all: &[(String, Vec<Record>)], tool: Tool, now: f64) -> Vec<Call> {
    let mut calls: Vec<Call> = Vec::new();
    for (ws, records) in all {
        let ctx = contexts(records);
        let mut open: Vec<Call> = Vec::new();
        let mut turn = 0_u32;
        for r in records {
            let Record::Claude(r) = r else { continue };
            if r.event == "Stop" || r.event == "UserPromptSubmit" {
                if r.event == "UserPromptSubmit" {
                    turn += 1;
                }
                open.clear();
                continue;
            }
            let (Some(name), Some(id)) = (r.tool.as_deref(), r.id.as_deref()) else {
                continue;
            };
            if name.is_empty() || id.is_empty() || !keep_tool(tool, name) {
                continue;
            }
            if r.event == "PreToolUse" {
                let call = Call {
                    ws: ws.clone(),
                    tool: name.to_owned(),
                    start: r.at,
                    end: None,
                    failed: false,
                    cls: r.cls.clone().filter(|v| !v.is_empty()),
                    label: r.label.clone().filter(|v| !v.is_empty()),
                    id: id.to_owned(),
                    turn,
                    pattern: r.pattern.clone().filter(|v| !v.is_empty()),
                    out: None,
                    err: None,
                    fail: None,
                    ctx: None,
                };
                // a repeated id replaces the call it opened in place, as a Map.set does
                if let Some(slot) = open.iter_mut().find(|c| c.id == id) {
                    *slot = call;
                } else {
                    open.push(call);
                }
            } else if r.event == "PostToolUse" || r.event == "PostToolUseFailure" {
                let Some(at) = open.iter().position(|c| c.id == id) else {
                    continue;
                };
                let mut done = open.remove(at);
                done.end = Some(r.at);
                done.failed = r.event == "PostToolUseFailure";
                done.out = r.out;
                done.err = r.err;
                done.fail = r.fail.clone().filter(|v| !v.is_empty());
                done.ctx = ctx.get(id).map(|c| (*c).clone());
                calls.push(done);
            }
        }
        calls.extend(open.into_iter().filter(|c| now - c.start < OPEN_MAX_MS));
    }
    calls.sort_by(|a, b| b.start.total_cmp(&a.start));
    calls
}

fn kind_of(c: &Call) -> Option<String> {
    let word = c.pattern.as_deref().or(c.label.as_deref())?;
    (!word.is_empty()).then(|| format!("{}:{word}", c.tool))
}

/// The calls `criteria` keeps, in their order. A call with no end yet is never slow; one with no recorded output size is never large.
#[must_use]
pub fn filter_calls(calls: &[Call], criteria: &Criteria) -> Vec<Call> {
    if criteria.is_empty() {
        return calls.to_vec();
    }
    let retried = criteria.retried.then(|| retried_ids(calls));
    calls
        .iter()
        .filter(|c| {
            criteria
                .slower_than_ms
                .is_none_or(|ms| c.end.is_some_and(|e| e - c.start > ms))
                && (!criteria.failed || c.failed)
                && retried
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&(c.ws.as_str(), c.id.as_str())))
                && criteria
                    .larger_than_chars
                    .is_none_or(|n| c.out.unwrap_or(0.0) + c.err.unwrap_or(0.0) > n)
        })
        .cloned()
        .collect()
}

/// `retriedOf`: the calls whose next call of the same turn started after they ended and was of the same kind.
fn retried_ids(calls: &[Call]) -> std::collections::HashSet<(&str, &str)> {
    let mut groups: HashMap<(&str, u32), Vec<&Call>> = HashMap::new();
    for c in calls {
        groups.entry((c.ws.as_str(), c.turn)).or_default().push(c);
    }
    let mut retried = std::collections::HashSet::new();
    for mut list in groups.into_values() {
        list.sort_by(|a, b| a.start.total_cmp(&b.start));
        for (i, item) in list.iter().enumerate() {
            let own = kind_of(item);
            let end = item.end.unwrap_or(item.start);
            let next = list.iter().skip(i + 1).find(|n| n.start >= end);
            if own.is_some()
                && let Some(next) = next
                && kind_of(next) == own
            {
                retried.insert((item.ws.as_str(), item.id.as_str()));
            }
        }
    }
    retried
}

fn result_word(c: &Call) -> &'static str {
    match (c.end, c.failed) {
        (None, _) => "running",
        (_, true) => "failed",
        _ => "ok",
    }
}

fn call_line(c: &Call, now: f64) -> String {
    let took = c.end.map_or_else(|| "-".to_owned(), |e| clock(e - c.start));
    let size = c.out.map_or_else(
        || " ".repeat(7),
        |out| {
            pad_start(
                &format!("{}ch", crate::num::js_str(out + c.err.unwrap_or(0.0))),
                7,
            )
        },
    );
    let ws: String = c.ws.chars().take(24).collect();
    format!(
        "  {} ago  {} {} {} {} {} {}  {}",
        pad_start(&clock(now - c.start), 5),
        pad_end(&ws, 24),
        pad_end(&c.tool, 8),
        pad_end(result_word(c), 7),
        pad_start(&took, 6),
        size,
        pad_start(&added_text(c.ctx.as_ref().and_then(|x| x.added)), 7),
        c.label.as_deref().unwrap_or(&c.tool),
    )
}

/// The text of `--by calls`: a header and the newest [`TEXT_LIMIT`] calls that matched.
#[must_use]
pub fn call_lines(
    read: usize,
    kept: &[Call],
    tool: Tool,
    criteria: &Criteria,
    now: f64,
) -> Vec<String> {
    let shown: Vec<&Call> = kept.iter().take(TEXT_LIMIT).collect();
    let name = match tool {
        Tool::All => "tool",
        Tool::Bash => "Bash",
        Tool::Repl => "REPL",
    };
    let head = format!(
        "{} of {read} {name} calls{}{}",
        kept.len(),
        if criteria.is_empty() { "" } else { " match" },
        if kept.len() > shown.len() {
            format!(", newest {}", shown.len())
        } else {
            String::new()
        },
    );
    std::iter::once(head)
        .chain(shown.into_iter().map(|c| call_line(c, now)))
        .collect()
}
