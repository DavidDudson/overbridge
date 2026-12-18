//! The spans of one workspace's turns, tool calls, waits, compactions and subagents.

use serde_json::{Map, Value, json};

use super::{At, hex, nano, text};
use crate::num::{js_str, num, to_f64};
use crate::ordered::Ordered;
use crate::reclaims::locale_cmp;
use crate::record::Usage;
use crate::summary::{
    CompactionRow, SubagentRow, ToolSpan, TurnRow, WaitKind, WaitSpan, context_of,
};

/// The model with the most calls, ties by name.
pub(super) fn top_model(models: &Ordered<f64>) -> Option<&str> {
    let mut best: Option<(&str, f64)> = None;
    for (table, total) in models.iter() {
        let better = best.is_none_or(|(bm, bn)| {
            let data = bn - *total;
            data > 0.0 || (data == 0.0 && locale_cmp(table, bm) == std::cmp::Ordering::Less)
        });
        if better {
            best = Some((table, *total));
        }
    }
    best.map(|second| second.0)
}

pub(super) fn model_counts(user: &Usage) -> Vec<String> {
    user.models
        .iter()
        .map(|(table, total)| format!("{table}={}", js_str(*total)))
        .collect()
}

/// A turn's tokens per model as one JSON string, since OTLP attributes cannot nest.
pub(super) fn by_model_json(user: &Usage) -> Option<String> {
    let by = user.by_model.as_ref()?;
    let mut table = Map::new();
    for (model, item) in by.iter() {
        table.insert(
            model.to_owned(),
            json!({"input": num(item.input), "output": num(item.output), "cacheCreate": num(item.cache_create), "cacheCreate1h": num(item.cache_create_1h), "cacheRead": num(item.cache_read), "calls": num(item.calls)}),
        );
    }
    serde_json::to_string(&Value::Object(table)).ok()
}

pub(super) fn cache_hit_rate(user: &Usage) -> Option<f64> {
    let all = context_of(&user.tokens);
    (all > 0.0).then(|| user.tokens.cache_read / all)
}

pub(super) const fn wait_kind(key_x: WaitKind) -> &'static str {
    match key_x {
        WaitKind::Permission => "blocked_permission",
        WaitKind::Question => "blocked_question",
        WaitKind::Idle => "idle",
        WaitKind::Away => "away",
    }
}

/// One span with its keys in the order the goldens fix.
pub(super) struct SpanOut {
    pub(super) trace: String,
    pub(super) id: String,
    pub(super) parent_in_literal: Option<String>,
    pub(super) name: &'static str,
    pub(super) start: f64,
    pub(super) end: f64,
    pub(super) attributes: At,
    pub(super) parent_after: Option<String>,
    pub(super) error: bool,
}

impl SpanOut {
    pub(super) fn json(self) -> Value {
        let mut table = Map::new();
        table.insert("traceId".to_owned(), Value::String(self.trace));
        table.insert("spanId".to_owned(), Value::String(self.id));
        if let Some(point) = self.parent_in_literal {
            table.insert("parentSpanId".to_owned(), Value::String(point));
        }
        table.insert("name".to_owned(), text(self.name));
        table.insert("kind".to_owned(), json!(1));
        table.insert(
            "startTimeUnixNano".to_owned(),
            Value::String(nano(self.start)),
        );
        table.insert("endTimeUnixNano".to_owned(), Value::String(nano(self.end)));
        table.insert("attributes".to_owned(), Value::Array(self.attributes.0));
        if let Some(point) = self.parent_after {
            table.insert("parentSpanId".to_owned(), Value::String(point));
        }
        if self.error {
            table.insert("status".to_owned(), json!({"code": 2}));
        }
        Value::Object(table)
    }
}

/// The trace, workspace and session the spans of one turn belong to.
struct Owner<'a> {
    trace: &'a str,
    ws: &'a str,
    session: &'a str,
}

fn wait_span(owner: &Owner<'_>, weight: &WaitSpan, total: usize, parent: Option<&str>) -> SpanOut {
    let Owner { trace, ws, session } = *owner;
    let mut at = At::default();
    at.str("overbridge.wait.kind", Some(wait_kind(weight.kind)))
        .str("overbridge.wait.tool", weight.tool.as_deref())
        .str("overbridge.workspace", Some(ws))
        .str("overbridge.session.id", Some(session));
    SpanOut {
        trace: trace.to_owned(),
        id: hex(
            &format!("{trace}|wait|{}|{total}", js_str(weight.start)),
            16,
        ),
        parent_in_literal: None,
        name: "overbridge.wait",
        start: weight.start,
        end: weight.end,
        attributes: at,
        parent_after: parent.map(str::to_owned),
        error: false,
    }
}

/// The attributes of a turn's `invoke_agent` span, one per line in the order the format lists them.
pub(super) fn turn_attributes(ws: &str, session: &str, item: &TurnRow) -> At {
    let user = item.usage.as_ref();
    let tk = user.map(|user| &user.tokens);

    let mut left = At::default();
    left.str("gen_ai.operation.name", Some("invoke_agent"))
        .str("gen_ai.provider.name", Some("anthropic"))
        .str(
            "gen_ai.request.model",
            user.and_then(|user| top_model(&user.models)),
        )
        .int("gen_ai.usage.input_tokens", tk.map(|item| item.input))
        .int("gen_ai.usage.output_tokens", tk.map(|item| item.output))
        .int(
            "gen_ai.usage.cache_creation.input_tokens",
            tk.map(|item| item.cache_create),
        )
        .int(
            "gen_ai.usage.cache_read.input_tokens",
            tk.map(|item| item.cache_read),
        )
        .int("overbridge.usage.input_total_tokens", tk.map(context_of))
        .int(
            "overbridge.usage.cache_creation_1h_tokens",
            tk.map(|item| item.cache_create_1h),
        )
        .int(
            "overbridge.usage.thinking_tokens",
            tk.map(|item| item.thinking),
        )
        .int("overbridge.usage.calls", tk.map(|item| item.calls))
        .int(
            "overbridge.usage.sidechain_calls",
            user.map(|user| user.sidechain_calls),
        )
        .int(
            "overbridge.usage.web_search_requests",
            tk.map(|item| item.web_search),
        )
        .int(
            "overbridge.usage.web_fetch_requests",
            tk.map(|item| item.web_fetch),
        )
        .dbl(
            "overbridge.usage.cache_hit_rate",
            user.and_then(cache_hit_rate),
        );
    if let Some(user) = user {
        left.strs("overbridge.usage.models", &model_counts(user));
    }
    left.str(
        "overbridge.usage.by_model",
        user.and_then(by_model_json).as_deref(),
    )
    .int(
        "overbridge.context.tokens",
        user.map(|user| user.last_context),
    )
    .int(
        "overbridge.context.peak_tokens",
        user.map(|user| user.peak_context),
    )
    .dbl("overbridge.cost.usd", item.cost_usd)
    .str("overbridge.workspace", Some(ws))
    .str("overbridge.session.id", Some(session))
    .int("overbridge.turn.index", Some(item.index))
    .int("overbridge.turn.tool_calls", Some(count(item.calls.len())))
    .int(
        "overbridge.turn.tool_failures",
        Some(count(item.calls.iter().filter(|ch| ch.failed).count())),
    )
    .int(
        "overbridge.turn.gap_before_ms",
        item.before.as_ref().map(|second| second.end - second.start),
    )
    .int("overbridge.turn.working_ms", Some(item.working_ms))
    .int("overbridge.turn.tool_ms", Some(item.tool_ms))
    .int(
        "overbridge.turn.blocked_ms",
        Some(item.permission_ms + item.question_ms),
    )
    .int("overbridge.turn.permission_ms", Some(item.permission_ms))
    .int("overbridge.turn.question_ms", Some(item.question_ms))
    .flag(
        "overbridge.turn.interrupted_before",
        item.interrupted_before,
    );
    left
}

pub(super) fn turn_spans(trace: &str, ws: &str, session: &str, item: &TurnRow) -> Vec<Value> {
    let mut skills: Vec<&str> = Vec::new();
    for ch in &item.calls {
        if let Some(label) = ch.label.as_deref().filter(|_| ch.tool == "Skill")
            && !skills.contains(&label)
        {
            skills.push(label);
        }
    }
    let id = |what: &str, at: f64, total: usize| {
        hex(&format!("{trace}|{what}|{}|{total}", js_str(at)), 16)
    };
    let turn_id = id("turn", item.start, 0);
    let user = item.usage.as_ref();
    let left = turn_attributes(ws, session, item);
    let turn = SpanOut {
        trace: trace.to_owned(),
        id: turn_id.clone(),
        parent_in_literal: None,
        name: "invoke_agent",
        start: item.start,
        end: item.end,
        attributes: left,
        parent_after: None,
        error: false,
    };

    let ctx = TurnCtx {
        trace,
        turn_id: &turn_id,
        user,
        cost: item.cost_usd,
        skills: &skills,
        id: &id,
    };
    let mut given: Vec<&str> = Vec::new();
    let mut calls = Vec::new();
    let owner = Owner { trace, ws, session };
    for (total, ch) in item.calls.iter().enumerate() {
        calls.push(call_span(&ctx, ch, total, &mut given));
    }

    let mut out = Vec::new();
    if let Some(second) = &item.before {
        out.push(wait_span(&owner, second, 0, None).json());
    }
    out.push(turn.json());
    out.extend(calls.into_iter().map(SpanOut::json));
    for (total, weight) in item.waits.iter().enumerate() {
        out.push(wait_span(&owner, weight, total.saturating_add(1), Some(&turn_id)).json());
    }
    out
}

/// What every tool-call span of one turn shares.
pub(super) struct TurnCtx<'a> {
    pub(super) trace: &'a str,
    pub(super) turn_id: &'a str,
    pub(super) user: Option<&'a Usage>,
    pub(super) cost: Option<f64>,
    pub(super) skills: &'a [&'a str],
    pub(super) id: &'a dyn Fn(&str, f64, usize) -> String,
}

pub(super) fn call_span<'a>(
    ctx: &TurnCtx<'_>,
    ch: &'a ToolSpan,
    total: usize,
    given: &mut Vec<&'a str>,
) -> SpanOut {
    let TurnCtx {
        trace,
        turn_id,
        user,
        cost,
        skills,
        id,
    } = *ctx;
    let mut left = At::default();
    left.str("gen_ai.operation.name", Some("execute_tool"))
        .str("gen_ai.tool.name", Some(&ch.tool))
        .str("overbridge.tool.cls", ch.cls.as_deref())
        .str("overbridge.tool.label", ch.label.as_deref())
        .int("overbridge.tool.out_chars", ch.out_chars)
        .int("overbridge.tool.err_chars", ch.err_chars)
        .int("overbridge.tool.out_lines", ch.out_lines)
        .str("overbridge.tool.fail", ch.fail.as_deref());
    // the turn's tokens and cost, split equally between the skills it invoked, on each skill's first call
    if let (true, Some(label), Some(user)) = (
        ch.tool == "Skill",
        ch.label.as_deref().filter(|length| !length.is_empty()),
        user,
    ) && !given.contains(&label)
    {
        given.push(label);
        let key_x = count(skills.len());
        left.int(
            "overbridge.skill.tokens",
            Some((context_of(&user.tokens) + user.tokens.output) / key_x),
        )
        .dbl("overbridge.skill.cost_usd", cost.map(|ch| ch / key_x));
    }
    SpanOut {
        trace: trace.to_owned(),
        id: id("tool", ch.start, total),
        parent_in_literal: Some(turn_id.to_owned()),
        name: "execute_tool",
        start: ch.start,
        end: ch.end,
        attributes: left,
        parent_after: None,
        error: ch.failed,
    }
}

pub(super) fn count(total: usize) -> f64 {
    to_f64(total)
}

pub(super) fn compaction_span(trace: &str, ws: &str, session: &str, ch: &CompactionRow) -> Value {
    let mut left = At::default();
    left.str("overbridge.compaction.trigger", ch.trigger.as_deref())
        .int("overbridge.compaction.context_before_tokens", ch.before)
        .int("overbridge.compaction.context_after_tokens", ch.after)
        .int(
            "overbridge.compaction.turns_since_previous",
            ch.turns_since_previous,
        )
        .str("overbridge.workspace", Some(ws))
        .str("overbridge.session.id", Some(session));
    SpanOut {
        trace: trace.to_owned(),
        id: hex(&format!("{trace}|compaction|{}", js_str(ch.at)), 16),
        parent_in_literal: None,
        name: "overbridge.compaction",
        start: ch.at,
        end: ch.at,
        attributes: left,
        parent_after: None,
        error: false,
    }
    .json()
}

pub(super) fn subagent_span(trace: &str, ws: &str, session: &str, string: &SubagentRow) -> Value {
    let user = string.usage.as_ref();
    let mut left = At::default();
    left.str("overbridge.subagent.id", Some(&string.agent))
        .str("overbridge.subagent.type", string.ty.as_deref())
        .int("overbridge.subagent.duration_ms", string.duration_ms)
        .int(
            "gen_ai.usage.input_tokens",
            user.map(|user| user.tokens.input),
        )
        .int(
            "gen_ai.usage.output_tokens",
            user.map(|user| user.tokens.output),
        )
        .int(
            "gen_ai.usage.cache_creation.input_tokens",
            user.map(|user| user.tokens.cache_create),
        )
        .int(
            "gen_ai.usage.cache_read.input_tokens",
            user.map(|user| user.tokens.cache_read),
        )
        .int("overbridge.usage.calls", user.map(|user| user.tokens.calls));
    if let Some(user) = user {
        left.strs("overbridge.usage.models", &model_counts(user));
    }
    left.dbl("overbridge.cost.usd", string.cost_usd)
        .str("overbridge.workspace", Some(ws))
        .str("overbridge.session.id", Some(session));
    SpanOut {
        trace: trace.to_owned(),
        id: hex(&format!("{trace}|subagent|{}", string.agent), 16),
        parent_in_literal: None,
        name: "overbridge.subagent",
        start: string.start.unwrap_or(string.end),
        end: string.end,
        attributes: left,
        parent_after: None,
        error: false,
    }
    .json()
}

pub(super) fn key_of(item: &TurnRow) -> String {
    item.session.clone().unwrap_or_else(|| "unknown".to_owned())
}
