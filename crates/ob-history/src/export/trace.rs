//! The OTLP/JSON span lines of the export: one `resourceSpans` request per workspace session.

use super::*;

fn wait_kind(k: WaitKind) -> &'static str {
    match k {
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
        let mut m = Map::new();
        m.insert("traceId".to_owned(), Value::String(self.trace));
        m.insert("spanId".to_owned(), Value::String(self.id));
        if let Some(p) = self.parent_in_literal {
            m.insert("parentSpanId".to_owned(), Value::String(p));
        }
        m.insert("name".to_owned(), text(self.name));
        m.insert("kind".to_owned(), json!(1));
        m.insert(
            "startTimeUnixNano".to_owned(),
            Value::String(nano(self.start)),
        );
        m.insert("endTimeUnixNano".to_owned(), Value::String(nano(self.end)));
        m.insert("attributes".to_owned(), Value::Array(self.attributes.0));
        if let Some(p) = self.parent_after {
            m.insert("parentSpanId".to_owned(), Value::String(p));
        }
        if self.error {
            m.insert("status".to_owned(), json!({"code": 2}));
        }
        Value::Object(m)
    }
}

fn wait_span(
    trace: &str,
    ws: &str,
    session: &str,
    w: &WaitSpan,
    n: usize,
    parent: Option<&str>,
) -> SpanOut {
    let mut at = At::default();
    at.str("overbridge.wait.kind", Some(wait_kind(w.kind)))
        .str("overbridge.wait.tool", w.tool.as_deref())
        .str("overbridge.workspace", Some(ws))
        .str("overbridge.session.id", Some(session));
    SpanOut {
        trace: trace.to_owned(),
        id: hex(&format!("{trace}|wait|{}|{n}", js_str(w.start)), 16),
        parent_in_literal: None,
        name: "overbridge.wait",
        start: w.start,
        end: w.end,
        attributes: at,
        parent_after: parent.map(str::to_owned),
        error: false,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one attribute per line, in the order the format lists them"
)]
fn turn_spans(trace: &str, ws: &str, session: &str, t: &TurnRow) -> Vec<Value> {
    let mut skills: Vec<&str> = Vec::new();
    for c in &t.calls {
        if let Some(label) = c.label.as_deref().filter(|_| c.tool == "Skill")
            && !skills.contains(&label)
        {
            skills.push(label);
        }
    }
    let id = |what: &str, at: f64, n: usize| hex(&format!("{trace}|{what}|{}|{n}", js_str(at)), 16);
    let turn_id = id("turn", t.start, 0);
    let u = t.usage.as_ref();
    let tk = u.map(|u| &u.tokens);

    let mut a = At::default();
    a.str("gen_ai.operation.name", Some("invoke_agent"))
        .str("gen_ai.provider.name", Some("anthropic"))
        .str("gen_ai.request.model", u.and_then(|u| top_model(&u.models)))
        .int("gen_ai.usage.input_tokens", tk.map(|t| t.input))
        .int("gen_ai.usage.output_tokens", tk.map(|t| t.output))
        .int(
            "gen_ai.usage.cache_creation.input_tokens",
            tk.map(|t| t.cache_create),
        )
        .int(
            "gen_ai.usage.cache_read.input_tokens",
            tk.map(|t| t.cache_read),
        )
        .int("overbridge.usage.input_total_tokens", tk.map(context_of))
        .int(
            "overbridge.usage.cache_creation_1h_tokens",
            tk.map(|t| t.cache_create_1h),
        )
        .int("overbridge.usage.thinking_tokens", tk.map(|t| t.thinking))
        .int("overbridge.usage.calls", tk.map(|t| t.calls))
        .int(
            "overbridge.usage.sidechain_calls",
            u.map(|u| u.sidechain_calls),
        )
        .int(
            "overbridge.usage.web_search_requests",
            tk.map(|t| t.web_search),
        )
        .int(
            "overbridge.usage.web_fetch_requests",
            tk.map(|t| t.web_fetch),
        )
        .dbl(
            "overbridge.usage.cache_hit_rate",
            u.and_then(cache_hit_rate),
        );
    if let Some(u) = u {
        a.strs("overbridge.usage.models", &model_counts(u));
    }
    a.str(
        "overbridge.usage.by_model",
        u.and_then(by_model_json).as_deref(),
    )
    .int("overbridge.context.tokens", u.map(|u| u.last_context))
    .int("overbridge.context.peak_tokens", u.map(|u| u.peak_context))
    .dbl("overbridge.cost.usd", t.cost_usd)
    .str("overbridge.workspace", Some(ws))
    .str("overbridge.session.id", Some(session))
    .int("overbridge.turn.index", Some(t.index))
    .int("overbridge.turn.tool_calls", Some(count(t.calls.len())))
    .int(
        "overbridge.turn.tool_failures",
        Some(count(t.calls.iter().filter(|c| c.failed).count())),
    )
    .int(
        "overbridge.turn.gap_before_ms",
        t.before.as_ref().map(|b| b.end - b.start),
    )
    .int("overbridge.turn.working_ms", Some(t.working_ms))
    .int("overbridge.turn.tool_ms", Some(t.tool_ms))
    .int(
        "overbridge.turn.blocked_ms",
        Some(t.permission_ms + t.question_ms),
    )
    .int("overbridge.turn.permission_ms", Some(t.permission_ms))
    .int("overbridge.turn.question_ms", Some(t.question_ms))
    .flag("overbridge.turn.interrupted_before", t.interrupted_before);
    let turn = SpanOut {
        trace: trace.to_owned(),
        id: turn_id.clone(),
        parent_in_literal: None,
        name: "invoke_agent",
        start: t.start,
        end: t.end,
        attributes: a,
        parent_after: None,
        error: false,
    };

    let mut given: Vec<&str> = Vec::new();
    let mut calls = Vec::new();
    for (n, c) in t.calls.iter().enumerate() {
        calls.push(call_span(
            trace, &turn_id, c, n, u, t.cost_usd, &skills, &mut given, &id,
        ));
    }

    let mut out = Vec::new();
    if let Some(b) = &t.before {
        out.push(wait_span(trace, ws, session, b, 0, None).json());
    }
    out.push(turn.json());
    out.extend(calls.into_iter().map(SpanOut::json));
    for (n, w) in t.waits.iter().enumerate() {
        out.push(wait_span(trace, ws, session, w, n + 1, Some(&turn_id)).json());
    }
    out
}

#[expect(
    clippy::too_many_arguments,
    reason = "the pieces of one tool-call span the turn already holds"
)]
#[expect(
    clippy::many_single_char_names,
    reason = "the names the surrounding spans use"
)]
fn call_span<'a>(
    trace: &str,
    turn_id: &str,
    c: &'a ToolSpan,
    n: usize,
    u: Option<&Usage>,
    cost: Option<f64>,
    skills: &[&str],
    given: &mut Vec<&'a str>,
    id: &dyn Fn(&str, f64, usize) -> String,
) -> SpanOut {
    let mut a = At::default();
    a.str("gen_ai.operation.name", Some("execute_tool"))
        .str("gen_ai.tool.name", Some(&c.tool))
        .str("overbridge.tool.cls", c.cls.as_deref())
        .str("overbridge.tool.label", c.label.as_deref())
        .int("overbridge.tool.out_chars", c.out_chars)
        .int("overbridge.tool.err_chars", c.err_chars)
        .int("overbridge.tool.out_lines", c.out_lines)
        .str("overbridge.tool.fail", c.fail.as_deref());
    // the turn's tokens and cost, split equally between the skills it invoked, on each skill's first call
    if let (true, Some(label), Some(u)) = (
        c.tool == "Skill",
        c.label.as_deref().filter(|l| !l.is_empty()),
        u,
    ) && !given.contains(&label)
    {
        given.push(label);
        let k = count(skills.len());
        a.int(
            "overbridge.skill.tokens",
            Some((context_of(&u.tokens) + u.tokens.output) / k),
        )
        .dbl("overbridge.skill.cost_usd", cost.map(|c| c / k));
    }
    SpanOut {
        trace: trace.to_owned(),
        id: id("tool", c.start, n),
        parent_in_literal: Some(turn_id.to_owned()),
        name: "execute_tool",
        start: c.start,
        end: c.end,
        attributes: a,
        parent_after: None,
        error: c.failed,
    }
}

#[expect(clippy::cast_precision_loss, reason = "a count is far below 2^53")]
pub(super) const fn count(n: usize) -> f64 {
    n as f64
}

fn compaction_span(trace: &str, ws: &str, session: &str, c: &CompactionRow) -> Value {
    let mut a = At::default();
    a.str("overbridge.compaction.trigger", c.trigger.as_deref())
        .int("overbridge.compaction.context_before_tokens", c.before)
        .int("overbridge.compaction.context_after_tokens", c.after)
        .int(
            "overbridge.compaction.turns_since_previous",
            c.turns_since_previous,
        )
        .str("overbridge.workspace", Some(ws))
        .str("overbridge.session.id", Some(session));
    SpanOut {
        trace: trace.to_owned(),
        id: hex(&format!("{trace}|compaction|{}", js_str(c.at)), 16),
        parent_in_literal: None,
        name: "overbridge.compaction",
        start: c.at,
        end: c.at,
        attributes: a,
        parent_after: None,
        error: false,
    }
    .json()
}

fn subagent_span(trace: &str, ws: &str, session: &str, s: &SubagentRow) -> Value {
    let u = s.usage.as_ref();
    let mut a = At::default();
    a.str("overbridge.subagent.id", Some(&s.agent))
        .str("overbridge.subagent.type", s.ty.as_deref())
        .int("overbridge.subagent.duration_ms", s.duration_ms)
        .int("gen_ai.usage.input_tokens", u.map(|u| u.tokens.input))
        .int("gen_ai.usage.output_tokens", u.map(|u| u.tokens.output))
        .int(
            "gen_ai.usage.cache_creation.input_tokens",
            u.map(|u| u.tokens.cache_create),
        )
        .int(
            "gen_ai.usage.cache_read.input_tokens",
            u.map(|u| u.tokens.cache_read),
        )
        .int("overbridge.usage.calls", u.map(|u| u.tokens.calls));
    if let Some(u) = u {
        a.strs("overbridge.usage.models", &model_counts(u));
    }
    a.dbl("overbridge.cost.usd", s.cost_usd)
        .str("overbridge.workspace", Some(ws))
        .str("overbridge.session.id", Some(session));
    SpanOut {
        trace: trace.to_owned(),
        id: hex(&format!("{trace}|subagent|{}", s.agent), 16),
        parent_in_literal: None,
        name: "overbridge.subagent",
        start: s.start.unwrap_or(s.end),
        end: s.end,
        attributes: a,
        parent_after: None,
        error: false,
    }
    .json()
}

fn key_of(t: &TurnRow) -> String {
    t.session.clone().unwrap_or_else(|| "unknown".to_owned())
}

/// The OTLP request lines for one workspace: a trace per session.
pub(super) fn trace_lines(
    w: &Workspace<'_>,
    records: &[&Record],
    prices: Option<&Prices>,
) -> Vec<Value> {
    let folded = fold_rows(records, prices);
    let (turns, summary) = (&folded.turns, &folded.summary);

    let mut sessions: Vec<(String, Vec<&TurnRow>)> = Vec::new();
    for t in turns {
        let k = key_of(t);
        match sessions.iter_mut().find(|(s, _)| *s == k) {
            Some((_, list)) => list.push(t),
            None => sessions.push((k, vec![t])),
        }
    }
    // a compaction or subagent belongs to the session of the turn that started before it
    let session_at = |at: f64, own: Option<&str>| -> String {
        let before = turns
            .iter()
            .rev()
            .find(|t| t.start <= at)
            .or_else(|| turns.first());
        own.map_or_else(
            || before.map_or_else(|| "unknown".to_owned(), key_of),
            str::to_owned,
        )
    };
    let mut extra: Vec<(String, Vec<&CompactionRow>, Vec<&SubagentRow>)> = Vec::new();
    let mut bucket = |k: String| -> usize {
        if let Some(i) = extra.iter().position(|(s, _, _)| *s == k) {
            i
        } else {
            extra.push((k, Vec::new(), Vec::new()));
            extra.len() - 1
        }
    };
    let mut place_c: Vec<(usize, &CompactionRow)> = Vec::new();
    for c in &folded.compactions {
        place_c.push((bucket(session_at(c.at, c.session.as_deref())), c));
    }
    let mut place_s: Vec<(usize, &SubagentRow)> = Vec::new();
    for s in &folded.subagents {
        place_s.push((bucket(session_at(s.end, None)), s));
    }
    for (i, c) in place_c {
        if let Some(e) = extra.get_mut(i) {
            e.1.push(c);
        }
    }
    for (i, s) in place_s {
        if let Some(e) = extra.get_mut(i) {
            e.2.push(s);
        }
    }
    for (k, _, _) in &extra {
        if !sessions.iter().any(|(s, _)| s == k) {
            sessions.push((k.clone(), Vec::new()));
        }
    }

    let rows: Vec<Value> = w
        .links
        .map_or_else(Vec::new, |l| prs::pr_rows(w.ws, records, l, prices));
    let agent = w.links.and_then(|l| field(l, "agent")).unwrap_or("claude");

    sessions
        .iter()
        .map(|(session, list)| {
            let trace = hex(&format!("{}|{session}", w.ws), 32);
            let ex = extra.iter().find(|(s, _, _)| s == session);
            let costs: Vec<f64> = list.iter().filter_map(|t| t.cost_usd).collect();
            let session_cost = (!costs.is_empty()).then(|| costs.iter().fold(0.0, |n, c| n + c));
            let unpriced = count(list.iter().filter(|t| t.usage.is_some() && t.cost_usd.is_none()).count());

            let mut r = At::default();
            r.str("service.name", Some("overbridge"))
                .str("overbridge.workspace", Some(w.ws))
                .str("overbridge.session.id", Some(session))
                .str("overbridge.agent", Some(agent))
                .dbl("overbridge.cost.usd", session_cost)
                .int(
                    "overbridge.cost.unpriced_turns",
                    list.iter().any(|t| t.usage.is_some()).then_some(unpriced),
                )
                .dbl(
                    "overbridge.workspace.cost_usd",
                    (summary.cost.priced > 0.0).then_some(summary.cost.usd),
                )
                .int("overbridge.compaction.count", ex.map(|e| count(e.1.len())))
                .int("overbridge.subagent.count", ex.map(|e| count(e.2.len())));
            if let Some((days, candidate)) = w.idle {
                r.dbl("overbridge.idle.days", Some(days)).flag("overbridge.idle.candidate", candidate);
            }
            r.extend(link_attributes(w.links, &rows));

            let mut spans: Vec<Value> = list.iter().flat_map(|t| turn_spans(&trace, w.ws, session, t)).collect();
            if let Some((_, cs, ss)) = ex {
                spans.extend(cs.iter().map(|c| compaction_span(&trace, w.ws, session, c)));
                spans.extend(ss.iter().map(|s| subagent_span(&trace, w.ws, session, s)));
            }
            json!({"resourceSpans": [{
                "resource": {"attributes": r.0},
                "scopeSpans": [{"scope": {"name": SCOPE_NAME, "version": js_str(EXPORT_VERSION)}, "spans": spans}],
            }]})
        })
        .collect()
}
