//! The OTLP/JSON span lines of the export: one `resourceSpans` request per workspace session.

use super::*;

const fn wait_kind(key_x: WaitKind) -> &'static str {
    match key_x {
        WaitKind::Permission => "blocked_permission",
        WaitKind::Question => "blocked_question",
        WaitKind::Idle => "idle",
        WaitKind::Away => "away",
    }
}

/// One span with its keys in the order the goldens fix.
struct SpanOut {
    trace: String,
    id: String,
    parent_in_literal: Option<String>,
    name: &'static str,
    start: f64,
    end: f64,
    attributes: At,
    parent_after: Option<String>,
    error: bool,
}

impl SpanOut {
    fn json(self) -> Value {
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

#[expect(
    clippy::too_many_lines,
    reason = "one attribute per line, in the order the format lists them"
)]
fn turn_spans(trace: &str, ws: &str, session: &str, item: &TurnRow) -> Vec<Value> {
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

    let mut given: Vec<&str> = Vec::new();
    let mut calls = Vec::new();
    let owner = Owner { trace, ws, session };
    let shared = CallShared {
        trace,
        turn_id: &turn_id,
        user,
        cost: item.cost_usd,
        skills: &skills,
        id: &id,
    };
    for (total, ch) in item.calls.iter().enumerate() {
        calls.push(call_span(&shared, ch, total, &mut given));
    }

    let mut out = Vec::new();
    if let Some(second) = &item.before {
        out.push(wait_span(&owner, second, 0, None).json());
    }
    out.push(turn.json());
    out.extend(calls.into_iter().map(SpanOut::json));
    for (total, weight) in item.waits.iter().enumerate() {
        out.push(wait_span(&owner, weight, total + 1, Some(&turn_id)).json());
    }
    out
}

/// What the tool-call spans of one turn share.
struct CallShared<'a> {
    trace: &'a str,
    turn_id: &'a str,
    user: Option<&'a Usage>,
    cost: Option<f64>,
    skills: &'a [&'a str],
    id: &'a dyn Fn(&str, f64, usize) -> String,
}

fn call_span<'a>(
    shared: &CallShared<'_>,
    ch: &'a ToolSpan,
    total: usize,
    given: &mut Vec<&'a str>,
) -> SpanOut {
    let CallShared {
        trace,
        turn_id,
        user,
        cost,
        skills,
        id,
    } = *shared;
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

#[expect(clippy::cast_precision_loss, reason = "a count is far below 2^53")]
pub(super) const fn count(total: usize) -> f64 {
    total as f64
}

fn compaction_span(trace: &str, ws: &str, session: &str, ch: &CompactionRow) -> Value {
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

fn subagent_span(trace: &str, ws: &str, session: &str, string: &SubagentRow) -> Value {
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

fn key_of(item: &TurnRow) -> String {
    item.session.clone().unwrap_or_else(|| "unknown".to_owned())
}

/// A session's turns, in order of first appearance.
fn group_sessions(turns: &[TurnRow]) -> Vec<(String, Vec<&TurnRow>)> {
    let mut sessions: Vec<(String, Vec<&TurnRow>)> = Vec::new();

    for item in turns {
        let key_x = key_of(item);

        match sessions.iter_mut().find(|(string, _)| *string == key_x) {
            Some((_, list)) => list.push(item),
            None => sessions.push((key_x, vec![item])),
        }
    }

    sessions
}

/// The compactions and subagents of one session.
type Extras<'a> = Vec<(String, Vec<&'a CompactionRow>, Vec<&'a SubagentRow>)>;

/// Each compaction and subagent filed under the session of the turn that started before it (or its own session).
fn extras_of<'a>(
    turns: &[TurnRow],
    compactions: &'a [CompactionRow],
    subagents: &'a [SubagentRow],
) -> Extras<'a> {
    let session_at = |at: f64, own: Option<&str>| -> String {
        let before = turns
            .iter()
            .rev()
            .find(|item| item.start <= at)
            .or_else(|| turns.first());

        own.map_or_else(
            || before.map_or_else(|| "unknown".to_owned(), key_of),
            str::to_owned,
        )
    };
    let mut extra: Extras<'a> = Vec::new();
    let mut bucket = |key_x: String| -> usize {
        extra
            .iter()
            .position(|(string, _, _)| *string == key_x)
            .unwrap_or_else(|| {
                extra.push((key_x, Vec::new(), Vec::new()));
                extra.len() - 1
            })
    };
    let place_c: Vec<(usize, &'a CompactionRow)> = compactions
        .iter()
        .map(|ch| (bucket(session_at(ch.at, ch.session.as_deref())), ch))
        .collect();
    let place_s: Vec<(usize, &'a SubagentRow)> = subagents
        .iter()
        .map(|string| (bucket(session_at(string.end, None)), string))
        .collect();

    for (idx, ch) in place_c {
        if let Some(err) = extra.get_mut(idx) {
            err.1.push(ch);
        }
    }

    for (idx, string) in place_s {
        if let Some(err) = extra.get_mut(idx) {
            err.2.push(string);
        }
    }

    extra
}

/// The OTLP request lines for one workspace: a trace per session.
pub(super) fn trace_lines(
    weight: &Workspace<'_>,
    records: &[&Record],
    prices: Option<&Prices>,
) -> Vec<Value> {
    let folded = fold_rows(records, prices);
    let (turns, summary) = (&folded.turns, &folded.summary);

    let mut sessions = group_sessions(turns);
    let extra = extras_of(turns, &folded.compactions, &folded.subagents);
    for (key_x, _, _) in &extra {
        if !sessions.iter().any(|(string, _)| string == key_x) {
            sessions.push((key_x.clone(), Vec::new()));
        }
    }

    let rows: Vec<Value> = weight.links.map_or_else(Vec::new, |length| {
        prs::pr_rows(weight.ws, records, length, prices)
    });
    let agent = weight
        .links
        .and_then(|length| field(length, "agent"))
        .unwrap_or("claude");

    sessions
        .iter()
        .map(|(session, list)| {
            let trace = hex(&format!("{}|{session}", weight.ws), 32);
            let ex = extra.iter().find(|(string, _, _)| string == session);
            let costs: Vec<f64> = list.iter().filter_map(|item| item.cost_usd).collect();
            let session_cost = (!costs.is_empty()).then(|| costs.iter().fold(0.0, |total, ch| total + ch));
            let unpriced = count(list.iter().filter(|item| item.usage.is_some() && item.cost_usd.is_none()).count());

            let mut row = At::default();
            row.str("service.name", Some("overbridge"))
                .str("overbridge.workspace", Some(weight.ws))
                .str("overbridge.session.id", Some(session))
                .str("overbridge.agent", Some(agent))
                .dbl("overbridge.cost.usd", session_cost)
                .int(
                    "overbridge.cost.unpriced_turns",
                    list.iter().any(|item| item.usage.is_some()).then_some(unpriced),
                )
                .dbl(
                    "overbridge.workspace.cost_usd",
                    (summary.cost.priced > 0.0).then_some(summary.cost.usd),
                )
                .int("overbridge.compaction.count", ex.map(|err| count(err.1.len())))
                .int("overbridge.subagent.count", ex.map(|err| count(err.2.len())));
            if let Some((days, candidate)) = weight.idle {
                row.dbl("overbridge.idle.days", Some(days)).flag("overbridge.idle.candidate", candidate);
            }
            row.extend(link_attributes(weight.links, &rows));

            let mut spans: Vec<Value> = list.iter().flat_map(|item| turn_spans(&trace, weight.ws, session, item)).collect();
            if let Some((_, cs, ss)) = ex {
                spans.extend(cs.iter().map(|ch| compaction_span(&trace, weight.ws, session, ch)));
                spans.extend(ss.iter().map(|string| subagent_span(&trace, weight.ws, session, string)));
            }
            json!({"resourceSpans": [{
                "resource": {"attributes": row.0},
                "scopeSpans": [{"scope": {"name": SCOPE_NAME, "version": js_str(EXPORT_VERSION)}, "spans": spans}],
            }]})
        })
        .collect()
}
