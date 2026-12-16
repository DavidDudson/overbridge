//! `overbridge stats export` (`src/stats-export.ts`): the performance history as JSON lines for analysis, byte for byte as the TypeScript wrote them.
//!
//! Line types, told apart by their top-level key: the manifest (`overbridge_export_version`), an OTLP/JSON `resourceSpans` request per
//! workspace session, a CTRF report per check run, and the `review`, `stage`, `denial`, `error`, `reviewer`, `usage`, `machine` and `limit`
//! lines. The format is documented in `docs/stats-export.md`. Pure: the caller reads the history and hands it over.

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::num::{js_str, num};
use crate::ordered::Ordered;
use crate::pressure::{Span, wait_facts};
use crate::prices::Prices;
use crate::reclaims::{self, locale_cmp};
use crate::record::{Check, Record, Usage, WsRecords};
use crate::review_report;
use crate::reviews;
use crate::series::{self, Series};
use crate::stages;
use crate::summary::{
    CompactionRow, SubagentRow, ToolSpan, TurnRow, WaitKind, WaitSpan, check_failed, context_of,
    fold_rows,
};
use crate::{prs, store};

/// `EXPORT_VERSION`.
pub const EXPORT_VERSION: f64 = 1.0;
/// Name of the instrumentation scope on every span.
pub const SCOPE_NAME: &str = "overbridge.stats";

/// One workspace of an export.
#[derive(Debug, Clone)]
pub struct Workspace<'a> {
    pub ws: &'a str,
    /// The whole history; the window is cut from it.
    pub all: &'a [Record],
    pub links: Option<&'a Value>,
    /// Days since the last turn, and whether it is an icebox candidate.
    pub idle: Option<(f64, bool)>,
}

/// What `buildExport` reads.
#[derive(Debug, Clone)]
pub struct Input<'a> {
    pub workspaces: Vec<Workspace<'a>>,
    pub prices: Option<&'a Prices>,
    pub max_parallel: Option<f64>,
    pub now: f64,
    /// Start of the window, epoch ms; none for all history.
    pub since: Option<f64>,
    pub generator: Option<&'a str>,
    pub full_commands: bool,
    /// The usage series and the longest gap a sample covers.
    pub usage: Option<(&'a Series, f64)>,
    /// The engine's error records.
    pub errors: Option<&'a [Record]>,
}

/// `new Date(ms).toISOString()`.
#[must_use]
pub fn iso(ms: f64) -> String {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "epoch ms is far below 2^63"
    )]
    let t = ms as i64;
    let days = t.div_euclid(86_400_000);
    let rest = t.rem_euclid(86_400_000);
    // days to civil date (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000
    )
}

fn hex(text: &str, len: usize) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push(char::from_digit(u32::from(b >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(b & 15), 16).unwrap_or('0'));
    }
    out.truncate(len);
    out
}

/// `Math.round`.
fn js_round(x: f64) -> f64 {
    let r = (x + 0.5).floor();
    if r == 0.0 { 0.0 } else { r }
}

/// `nano(ms)`: ms as nanoseconds in a string.
fn nano(ms: f64) -> String {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "epoch ms is far below 2^63"
    )]
    let n = js_round(ms) as i128;
    (n * 1_000_000).to_string()
}

fn text(s: &str) -> Value {
    Value::String(s.to_owned())
}

/// The typed OTLP attributes of one span or resource, in the order they are added; an absent fact adds none.
#[derive(Default)]
struct At(Vec<Value>);

impl At {
    fn one(&mut self, key: &str, value: Value) -> &mut Self {
        let mut kv = Map::new();
        kv.insert("key".to_owned(), text(key));
        kv.insert("value".to_owned(), value);
        self.0.push(Value::Object(kv));
        self
    }

    fn str(&mut self, key: &str, v: Option<&str>) -> &mut Self {
        match v {
            Some(v) => self.one(key, json!({"stringValue": v})),
            None => self,
        }
    }

    fn int(&mut self, key: &str, v: Option<f64>) -> &mut Self {
        match v {
            Some(v) => self.one(key, json!({"intValue": js_str(js_round(v))})),
            None => self,
        }
    }

    fn dbl(&mut self, key: &str, v: Option<f64>) -> &mut Self {
        match v {
            Some(v) => self.one(key, json!({"doubleValue": num(v)})),
            None => self,
        }
    }

    fn flag(&mut self, key: &str, v: bool) -> &mut Self {
        self.one(key, json!({"boolValue": v}))
    }

    fn strs(&mut self, key: &str, v: &[String]) -> &mut Self {
        let values: Vec<Value> = v.iter().map(|s| json!({"stringValue": s})).collect();
        self.one(key, json!({"arrayValue": {"values": values}}))
    }

    fn ints(&mut self, key: &str, v: &[f64]) -> &mut Self {
        let values: Vec<Value> = v.iter().map(|n| json!({"intValue": js_str(*n)})).collect();
        self.one(key, json!({"arrayValue": {"values": values}}))
    }

    fn flags(&mut self, key: &str, v: &[bool]) -> &mut Self {
        let values: Vec<Value> = v.iter().map(|b| json!({"boolValue": b})).collect();
        self.one(key, json!({"arrayValue": {"values": values}}))
    }

    fn extend(&mut self, more: Self) -> &mut Self {
        self.0.extend(more.0);
        self
    }
}

fn field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn number(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

/// The attributes that tie a workspace to its repos, branches, PRs and work items. Arrays line up: entry n of each `overbridge.pr.*` is the same PR.
#[allow(
    clippy::too_many_lines,
    reason = "one attribute per line, in the order the format lists them"
)]
fn link_attributes(links: Option<&Value>, rows: &[Value]) -> At {
    let mut a = At::default();
    let Some(links) = links else {
        return a;
    };
    let repos = list(links, "repos");
    let prs: Vec<(&Value, &Value)> = repos
        .iter()
        .flat_map(|r| list(r, "prs").iter().map(move |p| (r, p)))
        .collect();
    let repo_name = |r: &Value| {
        field(r, "slug")
            .or_else(|| field(r, "repo"))
            .unwrap_or_default()
            .to_owned()
    };
    let items = list(links, "items");
    let of_prs = |pick: &dyn Fn(&Value) -> String| -> Vec<String> {
        prs.iter().map(|(_, p)| pick(p)).collect()
    };
    let times = |a: &mut At, key: &str, field_name: &str| {
        if !rows.is_empty() {
            a.strs(
                key,
                &of_prs(&|p| field(p, field_name).unwrap_or_default().to_owned()),
            );
        }
    };
    let named = |a: &mut At, key: &str, pick: &str| {
        if !rows.is_empty() {
            let v: Vec<f64> = (0..prs.len())
                .map(|i| rows.get(i).and_then(|r| number(r, pick)).unwrap_or(-1.0))
                .collect();
            a.ints(key, &v);
        }
    };

    a.strs(
        "overbridge.repo",
        &repos.iter().map(repo_name).collect::<Vec<_>>(),
    );
    a.strs(
        "overbridge.repo.name",
        &repos
            .iter()
            .map(|r| field(r, "repo").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    a.strs(
        "overbridge.branch",
        &repos
            .iter()
            .filter_map(|r| {
                field(r, "branch")
                    .filter(|b| !b.is_empty())
                    .map(str::to_owned)
            })
            .collect::<Vec<_>>(),
    );
    a.ints(
        "overbridge.pr.number",
        &prs.iter()
            .map(|(_, p)| number(p, "number").unwrap_or(f64::NAN))
            .collect::<Vec<_>>(),
    );
    a.strs(
        "overbridge.pr.repo",
        &prs.iter().map(|(r, _)| repo_name(r)).collect::<Vec<_>>(),
    );
    a.strs(
        "overbridge.pr.url",
        &of_prs(&|p| field(p, "url").unwrap_or_default().to_owned()),
    );
    a.strs(
        "overbridge.pr.state",
        &of_prs(&|p| field(p, "state").unwrap_or("unknown").to_owned()),
    );
    a.strs(
        "overbridge.pr.merged_at",
        &of_prs(&|p| field(p, "mergedAt").unwrap_or_default().to_owned()),
    );
    a.strs(
        "overbridge.pr.stack_layer",
        &of_prs(&|p| match p.get("layer") {
            Some(l) if l.is_object() => format!(
                "{}/{}",
                js_str(number(l, "n").unwrap_or(f64::NAN)),
                js_str(number(l, "of").unwrap_or(f64::NAN))
            ),
            _ => String::new(),
        }),
    );
    a.flags(
        "overbridge.pr.claimed",
        &prs.iter()
            .map(|(r, p)| number(r, "claimedPr").is_some_and(|c| number(p, "number") == Some(c)))
            .collect::<Vec<_>>(),
    );
    a.strs(
        "overbridge.item.id",
        &items
            .iter()
            .map(|i| field(i, "id").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    a.strs(
        "overbridge.item.provider",
        &items
            .iter()
            .map(|i| field(i, "provider").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    a.strs(
        "overbridge.item.title",
        &items
            .iter()
            .map(|i| field(i, "title").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    a.str(
        "overbridge.links.json",
        serde_json::to_string(links).ok().as_deref(),
    );
    times(&mut a, "overbridge.pr.created_at", "createdAt");
    times(&mut a, "overbridge.pr.ready_at", "readyAt");
    times(&mut a, "overbridge.pr.first_green_at", "firstGreenAt");
    times(&mut a, "overbridge.pr.first_review_at", "firstReviewAt");
    times(&mut a, "overbridge.pr.approved_at", "approvedAt");
    times(&mut a, "overbridge.pr.first_commit_at", "firstCommitAt");
    for (key, pick) in [
        ("overbridge.pr.open_to_green_ms", "openToGreenMs"),
        ("overbridge.pr.green_to_merge_ms", "greenToMergeMs"),
        ("overbridge.pr.open_to_merge_ms", "openToMergeMs"),
        ("overbridge.pr.review_wait_ms", "reviewWaitMs"),
        ("overbridge.pr.review_resolve_ms", "reviewResolveMs"),
        ("overbridge.pr.turns", "turns"),
        ("overbridge.pr.check_reruns", "checkReruns"),
        ("overbridge.pr.commits_after_open", "commitsAfterOpen"),
    ] {
        named(&mut a, key, pick);
    }
    if !rows.is_empty() {
        let costs: Vec<String> = (0..prs.len())
            .map(|i| {
                rows.get(i)
                    .and_then(|r| number(r, "costUsd"))
                    .map_or_else(String::new, js_str)
            })
            .collect();
        a.strs("overbridge.pr.cost_usd", &costs);
    }
    if let Some(c) = prs::cycle(links) {
        let strs_of =
            |k: &str| -> Option<String> { c.get(k).and_then(Value::as_str).map(str::to_owned) };
        let ids: Vec<String> =
            c.get("items")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |l| {
                    l.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                });
        a.strs("overbridge.cycle.item.id", &ids);
        a.str(
            "overbridge.cycle.created_at",
            strs_of("createdAt").as_deref(),
        );
        a.str(
            "overbridge.cycle.first_commit_at",
            strs_of("firstCommitAt").as_deref(),
        );
        a.str(
            "overbridge.cycle.pr_opened_at",
            strs_of("prOpenedAt").as_deref(),
        );
        a.str("overbridge.cycle.merged_at", strs_of("mergedAt").as_deref());
        let ms = |k: &str| c.get(k).and_then(Value::as_f64);
        a.int("overbridge.cycle.to_first_commit_ms", ms("toFirstCommitMs"));
        a.int("overbridge.cycle.to_pr_ms", ms("toPrMs"));
        a.int("overbridge.cycle.to_merge_ms", ms("toMergeMs"));
        a.int("overbridge.cycle.total_ms", ms("totalMs"));
    }
    a
}

/// The model with the most calls, ties by name.
fn top_model(models: &Ordered<f64>) -> Option<&str> {
    let mut best: Option<(&str, f64)> = None;
    for (m, n) in models.iter() {
        let better = best.is_none_or(|(bm, bn)| {
            let d = bn - *n;
            d > 0.0 || (d == 0.0 && locale_cmp(m, bm) == std::cmp::Ordering::Less)
        });
        if better {
            best = Some((m, *n));
        }
    }
    best.map(|b| b.0)
}

fn model_counts(u: &Usage) -> Vec<String> {
    u.models
        .iter()
        .map(|(m, n)| format!("{m}={}", js_str(*n)))
        .collect()
}

/// A turn's tokens per model as one JSON string, since OTLP attributes cannot nest.
fn by_model_json(u: &Usage) -> Option<String> {
    let by = u.by_model.as_ref()?;
    let mut m = Map::new();
    for (model, t) in by.iter() {
        m.insert(
            model.to_owned(),
            json!({"input": num(t.input), "output": num(t.output), "cacheCreate": num(t.cache_create), "cacheCreate1h": num(t.cache_create_1h), "cacheRead": num(t.cache_read), "calls": num(t.calls)}),
        );
    }
    serde_json::to_string(&Value::Object(m)).ok()
}

fn cache_hit_rate(u: &Usage) -> Option<f64> {
    let all = context_of(&u.tokens);
    (all > 0.0).then(|| u.tokens.cache_read / all)
}

fn wait_kind(k: WaitKind) -> &'static str {
    match k {
        WaitKind::Permission => "blocked_permission",
        WaitKind::Question => "blocked_question",
        WaitKind::Idle => "idle",
        WaitKind::Away => "away",
    }
}

/// One span with its keys in the order the TypeScript literal writes them.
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

#[allow(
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

#[allow(
    clippy::too_many_arguments,
    reason = "the pieces of one tool-call span the turn already holds"
)]
#[allow(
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

#[allow(clippy::cast_precision_loss, reason = "a count is far below 2^53")]
const fn count(n: usize) -> f64 {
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
fn trace_lines(w: &Workspace<'_>, records: &[&Record], prices: Option<&Prices>) -> Vec<Value> {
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

/// A run of `overbridge check` with the workspace it came from, for the queue facts of the export.
struct Run<'a> {
    ws: &'a str,
    repo: &'a str,
    span: Span<'a>,
}

/// CTRF's status for a check run: a killed run is neither a pass nor a failure of the command.
fn ctrf_status(r: &Check) -> &'static str {
    if r.killed == Some(true) {
        "other"
    } else if check_failed(r) {
        "failed"
    } else {
        "passed"
    }
}

fn ctrf_report(
    ws: &str,
    r: &Check,
    now: f64,
    full: bool,
    wait: Option<(f64, Option<f64>, Option<f64>)>,
) -> Value {
    let status = ctrf_status(r);
    let start = r.at - r.run_ms;
    let mut extra = Map::new();
    extra.insert("cls".to_owned(), text(&r.cls));
    let command = if full {
        r.full.as_deref().unwrap_or(&r.command)
    } else {
        &r.command
    };
    extra.insert("command".to_owned(), text(command));
    extra.insert("exit".to_owned(), num(r.exit));
    extra.insert("queue_ms".to_owned(), num(r.queued_ms));
    extra.insert("killed".to_owned(), Value::Bool(r.killed == Some(true)));
    if let Some((depth, cap, gate)) = wait {
        extra.insert("queue_depth".to_owned(), num(depth));
        if let Some(c) = cap {
            extra.insert("cap_wait_ms".to_owned(), num(c));
        }
        if let Some(g) = gate {
            extra.insert("gate_wait_ms".to_owned(), num(g));
        }
    }
    if let Some(nx) = &r.nx {
        extra.insert("nx_hit".to_owned(), num(nx.hit));
        extra.insert("nx_miss".to_owned(), num(nx.miss));
        extra.insert("nx_replay".to_owned(), num(nx.replay));
        if let Some(s) = nx.startup_ms {
            extra.insert("nx_startup_ms".to_owned(), num(s));
        }
        if let Some(d) = nx.daemon {
            extra.insert("nx_daemon".to_owned(), Value::Bool(d));
        }
    }
    let h = hex(
        &format!("{ws}|check|{}|{}|{}", js_str(r.at), r.repo, r.command),
        32,
    );
    let id = format!(
        "{}-{}-{}-{}-{}",
        h.get(0..8).unwrap_or_default(),
        h.get(8..12).unwrap_or_default(),
        h.get(12..16).unwrap_or_default(),
        h.get(16..20).unwrap_or_default(),
        h.get(20..32).unwrap_or_default()
    );
    json!({
        "reportFormat": "CTRF",
        "specVersion": "0.0.0",
        "reportId": id,
        "timestamp": iso(now),
        "generatedBy": "overbridge",
        "results": {
            "tool": {"name": "overbridge check"},
            "summary": {
                "tests": 1,
                "passed": i32::from(status == "passed"),
                "failed": i32::from(status == "failed"),
                "pending": 0,
                "skipped": 0,
                "other": i32::from(status == "other"),
                "start": num(start),
                "stop": num(r.at),
            },
            "tests": [{
                "name": r.group.as_deref().unwrap_or(&r.command),
                "status": status,
                "duration": num(r.run_ms),
                "suite": r.repo,
                "extra": Value::Object(extra),
            }],
            "extra": {"workspace": ws, "repo": r.repo, "queue_ms": num(r.queued_ms)},
        },
    })
}

/// `GROUP_OF`: the group of a known stage.
fn group_of(stage: &str) -> Option<&'static str> {
    match stage {
        "plan" | "implement" | "check" | "check-fix" | "mob-review" | "review-fix" => Some("local"),
        "pr" | "ci" | "ci-fix" => Some("remote"),
        "ai-review" | "ai-fix" | "human-review" | "human-fix" => Some("people"),
        "sync-main" | "mergeable" | "merged" => Some("land"),
        _ => None,
    }
}

fn stage_lines(
    ws: &str,
    all: &[&Record],
    now: f64,
    since: f64,
    prices: Option<&Prices>,
) -> Vec<Value> {
    let spans = stages::export_spans(all, now, since, prices);
    let last = spans.len().saturating_sub(1);
    spans
        .iter()
        .enumerate()
        .map(|(i, sp)| {
            let s = &sp.stats;
            let mut m = Map::new();
            let mut put = |k: &str, v: Value| {
                m.insert(k.to_owned(), v);
            };
            put("workspace", text(ws));
            put("stage", text(sp.stage));
            put("entry", num(count(sp.entry)));
            put("start", Value::String(iso(sp.start)));
            put("end", Value::String(iso(sp.end)));
            put(
                "open",
                Value::Bool(i == last && sp.end >= now && sp.stage != "merged"),
            );
            for (k, v) in [
                ("wall_ms", s.wall_ms),
                ("turns", s.turns),
                ("turn_ms", s.turn_ms),
                ("model_ms", s.model_ms),
                ("tool_ms", s.tool_ms),
                ("permission_ms", s.permission_ms),
                ("question_ms", s.question_ms),
                ("idle_ms", s.idle_ms),
                ("away_ms", s.away_ms),
                ("external_wait_ms", s.external_wait_ms),
                ("tool_calls", s.tool_calls),
                ("input_tokens", s.input_tokens),
                ("output_tokens", s.output_tokens),
                ("cache_read_tokens", s.cache_read_tokens),
                ("cache_creation_tokens", s.cache_create_tokens),
                ("unpriced_turns", s.unpriced_turns),
                ("checks", s.checks),
                ("check_failures", s.check_failures),
                ("check_queue_ms", s.check_queue_ms),
                ("check_run_ms", s.check_run_ms),
                ("subagents", s.subagents),
                ("subagent_tokens", s.subagent_tokens),
            ] {
                put(k, num(v));
            }
            if s.priced_turns > 0.0 {
                put("cost_usd", num(s.cost_usd));
            }
            if s.priced_subagents > 0.0 {
                put("subagent_cost_usd", num(s.subagent_cost_usd));
            }
            if let Some(g) = group_of(sp.stage) {
                put("group", text(g));
            }
            if let Some(f) = sp.from {
                put("from", text(f));
            }
            if let Some(c) = sp.cell {
                put("cell", text(c));
            }
            json!({"stage": Value::Object(m)})
        })
        .collect()
}

fn denial_lines(within: &[WsRecords<'_>]) -> Vec<Value> {
    let rows = reclaims::denials(within);
    rows.as_array().map_or_else(Vec::new, |rows| {
        rows.iter()
            .map(|r| {
                let names: Vec<Value> = list(r, "workspaces").to_vec();
                json!({"denial": {
                    "source": r.get("source"),
                    "rule": r.get("rule"),
                    "reason": r.get("reason"),
                    "count": r.get("count"),
                    "workspaces": names.len(),
                    "workspace_names": names,
                    "tools": r.get("tools"),
                    "command_classes": r.get("commandClasses"),
                    "first_seen": iso(number(r, "firstAt").unwrap_or(0.0)),
                    "last_seen": iso(number(r, "lastAt").unwrap_or(0.0)),
                }})
            })
            .collect()
    })
}

fn error_lines(records: &[Record], since: f64) -> Vec<Value> {
    let rows = reclaims::errors(records, since);
    rows.as_array().map_or_else(Vec::new, |rows| {
        rows.iter()
            .map(|r| {
                let names: Vec<Value> = list(r, "workspaces").to_vec();
                let mut m = Map::new();
                let mut put = |k: &str, v: Value| {
                    m.insert(k.to_owned(), v);
                };
                put(
                    "component",
                    r.get("component").cloned().unwrap_or(Value::Null),
                );
                put("message", r.get("message").cloned().unwrap_or(Value::Null));
                put("fingerprint", r.get("fp").cloned().unwrap_or(Value::Null));
                put("count", r.get("count").cloned().unwrap_or(Value::Null));
                put(
                    "first_seen",
                    Value::String(iso(number(r, "firstAt").unwrap_or(0.0))),
                );
                put(
                    "last_seen",
                    Value::String(iso(number(r, "lastAt").unwrap_or(0.0))),
                );
                put("workspaces", json!(names.len()));
                put("workspace_names", Value::Array(names));
                put(
                    "fatal",
                    r.get("fatal").cloned().unwrap_or(Value::Bool(false)),
                );
                for (k, from) in [("build", "build"), ("frame", "frame"), ("stack", "stack")] {
                    if let Some(v) = field(r, from).filter(|s| !s.is_empty()) {
                        put(k, text(v));
                    }
                }
                json!({"error": Value::Object(m)})
            })
            .collect()
    })
}

fn reviewer_lines(ws: &[(&str, Vec<&Record>)], prices: Option<&Prices>) -> Vec<Value> {
    let panels: Vec<(String, Value)> = ws
        .iter()
        .flat_map(|(name, records)| reviews::panels_of(name, records, prices))
        .collect();
    review_report::reviewer_rows(&panels)
        .iter()
        .map(|m| {
            let found = |k: &str| {
                m.get("found")
                    .and_then(|f| f.get(k))
                    .cloned()
                    .unwrap_or(Value::Null)
            };
            let mut out = Map::new();
            let mut put = |k: &str, v: Value| {
                out.insert(k.to_owned(), v);
            };
            let get = |k: &str| m.get(k).cloned().unwrap_or(Value::Null);
            put("name", get("name"));
            put("runs", get("runs"));
            put("failed", get("failed"));
            put("skipped", get("skipped"));
            put("skipped_rate", get("skippedRate"));
            put("total_ms", get("totalMs"));
            put("found", get("foundTotal"));
            put("found_change_requested", found("changeRequested"));
            put("found_nit", found("nit"));
            put("found_future", found("future"));
            put("kept", get("kept"));
            put("useful", get("useful"));
            put("hit_rate", get("hitRate"));
            for (to, from) in [
                ("median_ms", "medianMs"),
                ("p95_ms", "p95Ms"),
                ("fixed_rate", "fixedRate"),
                ("duplicate_rate", "duplicateRate"),
                ("useful_per_minute", "usefulPerMin"),
                ("useful_per_usd", "usefulPerUsd"),
                ("cost_usd", "costUsd"),
                ("verdict", "verdict"),
            ] {
                if let Some(v) = m.get(from) {
                    put(to, v.clone());
                }
            }
            json!({"reviewer": Value::Object(out)})
        })
        .collect()
}

/// `Math.round(n * 100) / 100`.
fn round2(n: f64) -> f64 {
    js_round(n * 100.0) / 100.0
}

fn stat(s: Option<&Value>) -> Value {
    let get = |k: &str| {
        s.and_then(|s| number(s, k))
            .map_or(Value::Null, |n| num(round2(n)))
    };
    json!({"avg": get("avg"), "p95": get("p95"), "max": get("max")})
}

/// `usageExportLines`: a `usage` line per workspace with samples, the `machine` line, a `limit` line per window.
fn usage_lines(series: &Series, now: f64, since: Option<f64>, gap_ms: f64) -> Vec<Value> {
    let from = since.unwrap_or(0.0);
    let mut out = Vec::new();

    let mut rows: Vec<Value> = series::usage_rows(series, from, now, gap_ms)
        .as_array()
        .cloned()
        .unwrap_or_default();
    rows.sort_by(|a, b| {
        locale_cmp(
            field(a, "ws").unwrap_or_default(),
            field(b, "ws").unwrap_or_default(),
        )
    });
    for r in &rows {
        out.push(json!({"usage": {
            "workspace": r.get("ws"),
            "samples": r.get("samples"),
            "covered_ms": r.get("coveredMs"),
            "memory_kb": stat(r.get("memKb")),
            "cpu_percent": stat(r.get("cpu")),
            "processes_max": r.get("procsMax"),
            "last_seen": iso(number(r, "lastAt").unwrap_or(0.0)),
        }}));
    }

    if let Some(view) = series::machine_view(series, from, now, gap_ms)
        && let Some(s) = view.get("stats")
    {
        let mut m = Map::new();
        let mut put = |k: &str, v: Value| {
            m.insert(k.to_owned(), v);
        };
        let get = |k: &str| s.get(k).cloned().unwrap_or(Value::Null);
        put("samples", get("samples"));
        put("covered_ms", get("coveredMs"));
        put("pressure_ms", get("pressureMs"));
        if s.get("cpu").is_some() {
            put("cpu_percent", stat(s.get("cpu")));
        }
        if s.get("load1").is_some() {
            put("load1", stat(s.get("load1")));
        }
        put("memory_used_percent", stat(s.get("memUsedPercent")));
        put("swap_used_percent", stat(s.get("swapUsedPercent")));
        put("memory_available_min_kb", get("memAvailMinKb"));
        let last = s.get("last").unwrap_or(&Value::Null);
        put(
            "memory_total_kb",
            last.get("memTotalKb").cloned().unwrap_or(Value::Null),
        );
        put(
            "last_seen",
            Value::String(iso(number(last, "at").unwrap_or(0.0))),
        );
        out.push(json!({"machine": Value::Object(m)}));
    }

    for (weekly, name) in [(false, "session"), (true, "weekly")] {
        let Some(s) = series::export_limit(series, weekly, from, now, gap_ms) else {
            continue;
        };
        let last = s.get("last").unwrap_or(&Value::Null);
        let mut m = Map::new();
        let mut put = |k: &str, v: Value| {
            m.insert(k.to_owned(), v);
        };
        let get = |k: &str| s.get(k).cloned().unwrap_or(Value::Null);
        put("window", text(name));
        put("samples", get("samples"));
        put("covered_ms", get("coveredMs"));
        put("percent_used", stat(s.get("pct")));
        put(
            "current_percent",
            last.get("pct").cloned().unwrap_or(Value::Null),
        );
        put(
            "resets_at",
            Value::String(iso(number(last, "resetsAt").unwrap_or(0.0) * 1000.0)),
        );
        put("windows", get("windows"));
        for (to, from_key) in [
            ("burn_percent_per_hour", "burnPerHour"),
            ("hours_to_limit", "hoursToLimit"),
            ("projected_percent_at_reset", "projectedPct"),
        ] {
            if let Some(v) = s.get(from_key) {
                put(to, v.clone());
            }
        }
        put("hits_limit", get("hitsLimit"));
        put(
            "last_seen",
            Value::String(iso(number(last, "at").unwrap_or(0.0))),
        );
        out.push(json!({"limit": Value::Object(m)}));
    }
    out
}

fn review_lines(ws: &str, records: &[&Record], prices: Option<&Prices>) -> Vec<Value> {
    reviews::enriched(records, prices)
        .into_iter()
        .map(|rec| {
            let mut m = Map::new();
            m.insert("workspace".to_owned(), text(ws));
            m.insert(
                "time".to_owned(),
                Value::String(iso(number(&rec, "at").unwrap_or(0.0))),
            );
            if let Value::Object(map) = rec {
                for (k, v) in map {
                    if k != "kind" && k != "at" {
                        m.insert(k, v);
                    }
                }
            }
            json!({"review": Value::Object(m)})
        })
        .collect()
}

/// Every line of an export, manifest first. Pure.
#[must_use]
#[allow(
    clippy::float_cmp,
    reason = "the TypeScript finds a run by `===` on its recorded times"
)]
pub fn build(input: &Input<'_>) -> Vec<Value> {
    let from = input.since.unwrap_or(0.0);
    let prices = input.prices;
    let windows: Vec<(&Workspace<'_>, Vec<&Record>)> = input
        .workspaces
        .iter()
        .map(|w| (w, w.all.iter().filter(|r| r.at() >= from).collect()))
        .collect();

    let mut manifest = Map::new();
    manifest.insert("overbridge_export_version".to_owned(), num(EXPORT_VERSION));
    manifest.insert("type".to_owned(), text("manifest"));
    manifest.insert("exported_at".to_owned(), Value::String(iso(input.now)));
    manifest.insert(
        "workspaces".to_owned(),
        Value::Array(input.workspaces.iter().map(|w| text(w.ws)).collect()),
    );
    if let Some(s) = input.since {
        manifest.insert("since".to_owned(), Value::String(iso(s)));
    }
    if let Some(g) = input.generator.filter(|g| !g.is_empty()) {
        manifest.insert("generator".to_owned(), text(g));
    }
    let mut lines = vec![Value::Object(manifest)];

    // every workspace's runs share one queue, so depth and waits are read across all of them
    let mut runs: Vec<Run<'_>> = Vec::new();
    for (w, records) in &windows {
        for r in records {
            if let Record::Check(c) = r {
                let run_start = c.at - c.run_ms;
                runs.push(Run {
                    ws: w.ws,
                    repo: &c.repo,
                    span: Span {
                        start: run_start - c.queued_ms,
                        run_start,
                        end: c.at,
                        waits: c.waits_ms.as_ref(),
                    },
                });
            }
        }
    }
    let spans: Vec<Span<'_>> = runs
        .iter()
        .map(|r| Span {
            start: r.span.start,
            run_start: r.span.run_start,
            end: r.span.end,
            waits: r.span.waits,
        })
        .collect();

    for (w, records) in &windows {
        lines.extend(trace_lines(w, records, prices));
        for r in records {
            if let Record::Check(c) = r {
                let run_start = c.at - c.run_ms;
                let me = runs.iter().position(|s| {
                    s.ws == w.ws
                        && s.repo == c.repo
                        && s.span.end == c.at
                        && s.span.run_start == run_start
                });
                let wait = me.filter(|_| c.queued_ms > 0.0).and_then(|i| {
                    let run = spans.get(i)?;
                    let (depth, waited, cap) = wait_facts(&spans, i, run, input.max_parallel);
                    Some((depth, cap, cap.map(|c| (waited - c).max(0.0))))
                });
                lines.push(ctrf_report(w.ws, c, input.now, input.full_commands, wait));
            }
        }
        lines.extend(review_lines(w.ws, records, prices));
        let whole: Vec<&Record> = w.all.iter().collect();
        lines.extend(stage_lines(w.ws, &whole, input.now, from, prices));
    }

    let within: Vec<WsRecords<'_>> = windows
        .iter()
        .map(|(w, records)| WsRecords {
            ws: w.ws,
            records: records.clone(),
        })
        .collect();
    lines.extend(denial_lines(&within));
    if let Some(errors) = input.errors {
        lines.extend(error_lines(errors, from));
    }
    let named: Vec<(&str, Vec<&Record>)> = windows.iter().map(|(w, r)| (w.ws, r.clone())).collect();
    lines.extend(reviewer_lines(&named, prices));
    if let Some((series, gap)) = input.usage {
        lines.extend(usage_lines(series, input.now, input.since, gap));
    }
    lines
}

/// `lastTurnAt`: when the newest prompt or stop was recorded.
fn last_turn_at(all: &[Record]) -> Option<f64> {
    all.iter()
        .filter_map(|r| match r {
            Record::Claude(c) if c.event == "Stop" || c.event == "UserPromptSubmit" => Some(c.at),
            _ => None,
        })
        .reduce(f64::max)
}

/// The idle days of a workspace and whether it is an icebox candidate: from its last turn (or, with none, its creation) in the whole history,
/// not the window, so a window with no turns is not an idle workspace.
#[must_use]
pub fn idle_of(
    all: &[Record],
    links: Option<&Value>,
    now: f64,
    idle_days: f64,
    claimed: bool,
) -> Option<(f64, bool)> {
    let base = last_turn_at(all).or_else(|| {
        links
            .and_then(|l| field(l, "created"))
            .filter(|c| !c.is_empty())
            .and_then(crate::time::parse_iso)
    })?;
    let days = ((now - base) / 86_400_000.0).max(0.0);
    Some((days, days >= idle_days && claimed))
}

/// Every workspace in `meta/history`, each with its whole history: what the command reads before `build`.
#[must_use]
pub fn read_history(meta: &std::path::Path) -> Vec<(String, Vec<Record>)> {
    let dir = meta.join("history");
    store::workspaces(&dir)
        .into_iter()
        .map(|ws| {
            let records = store::read_records(&dir, &ws, 0.0);
            (ws, records)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// The records of one workspace, read the way the command reads them.
    fn load(lines: &[&str]) -> Vec<Record> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("w.jsonl"), lines.join("\n") + "\n").unwrap();
        store::read_records(dir.path(), "w", 0.0)
    }

    fn input(all: &[Record], now: f64) -> Input<'_> {
        Input {
            workspaces: vec![Workspace {
                ws: "w",
                all,
                links: None,
                idle: None,
            }],
            prices: None,
            max_parallel: None,
            now,
            since: None,
            generator: None,
            full_commands: false,
            usage: None,
            errors: None,
        }
    }

    /// The first key of each line: its type.
    fn kinds(lines: &[Value]) -> Vec<String> {
        lines
            .iter()
            .filter_map(|l| l.as_object()?.keys().next().cloned())
            .collect()
    }

    fn attr<'a>(attributes: &'a Value, key: &str) -> Option<&'a Value> {
        attributes
            .as_array()?
            .iter()
            .find(|a| a["key"] == key)
            .map(|a| &a["value"])
    }

    const TURN: [&str; 3] = [
        r#"{"at":180000,"kind":"claude","event":"UserPromptSubmit","session":"s1"}"#,
        r#"{"at":240000,"kind":"claude","event":"Stop","session":"s1"}"#,
        r#"{"at":240000,"kind":"usage","input":1000000,"output":100000,"cacheCreate":0,"cacheCreate1h":0,"cacheRead":0,"thinking":0,"calls":2,"webSearch":0,"webFetch":0,"models":{"model-a":2},"lastContext":1000,"peakContext":1000,"sidechainCalls":0}"#,
    ];

    fn prices() -> Prices {
        serde_json::from_value(json!({"model-a": {"input": 3, "output": 15, "cacheWrite5m": 3.75, "cacheWrite1h": 6, "cacheRead": 0.3}})).unwrap()
    }

    fn resource(lines: &[Value]) -> Value {
        let trace = lines
            .iter()
            .find(|l| l.get("resourceSpans").is_some())
            .unwrap();
        trace["resourceSpans"][0]["resource"]["attributes"].clone()
    }

    #[rstest]
    #[case::the_start_of_time(0.0, "1970-01-01T00:00:00.000Z")]
    #[case::millis(1_234.0, "1970-01-01T00:00:01.234Z")]
    #[case::a_leap_day(951_782_400_000.0, "2000-02-29T00:00:00.000Z")]
    #[case::the_fixture_clock(1_760_000_000_000.0, "2025-10-09T08:53:20.000Z")]
    fn iso_is_to_iso_string(#[case] ms: f64, #[case] want: &str) {
        assert_eq!(iso(ms), want);
    }

    #[test]
    fn a_denial_per_case_cut_to_the_window() {
        let denial = |at: u32| {
            format!(
                r#"{{"at":{at},"kind":"denial","source":"guard","tool":"Bash","rule":"guard:branch-changes-go-through-overbridge-checkout","reason":"branch changes go through `overbridge checkout`"}}"#
            )
        };
        let all = load(&[&denial(100_000), &denial(200_000)]);
        let mut it = input(&all, 1_000_000.0);
        it.since = Some(150_000.0);
        let lines = build(&it);

        assert_eq!(
            lines.first(),
            Some(
                &json!({"overbridge_export_version": 1, "type": "manifest", "exported_at": "1970-01-01T00:16:40.000Z", "workspaces": ["w"], "since": "1970-01-01T00:02:30.000Z"})
            )
        );
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.get("denial").is_some())
                .collect::<Vec<_>>(),
            vec![&json!({"denial": {
                "source": "guard",
                "rule": "guard:branch-changes-go-through-overbridge-checkout",
                "reason": "branch changes go through `overbridge checkout`",
                "count": 1,
                "workspaces": 1,
                "workspace_names": ["w"],
                "tools": ["Bash"],
                "command_classes": [],
                "first_seen": "1970-01-01T00:03:20.000Z",
                "last_seen": "1970-01-01T00:03:20.000Z",
            }})]
        );
    }

    #[test]
    fn error_lines_come_from_the_engine_records_only() {
        let dir = tempfile::tempdir().unwrap();
        let line = |at: u32, fp: &str, count: u32, extra: &str| {
            format!(
                r#"{{"kind":"engine-error","at":{at},"fp":"{fp}","component":"server","message":"boom {fp}","count":{count}{extra}}}"#
            )
        };
        std::fs::write(
            dir.path().join("@engine.jsonl"),
            [
                line(10, "a", 1, ""),
                line(20, "a", 4, r#","ws":"w1""#),
                line(5, "old", 1, ""),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let errors = store::read_records(dir.path(), "@engine", 0.0);
        let mut it = input(&[], 1000.0);
        it.workspaces.clear();
        let without = build(&it);

        it.errors = Some(&errors);
        let with = build(&it);

        assert_eq!(kinds(&without), ["overbridge_export_version"]);
        assert_eq!(
            kinds(&with),
            ["overbridge_export_version", "error", "error"]
        );
        assert_eq!(with[1]["error"]["fingerprint"], "a");
        assert_eq!(with[1]["error"]["count"], 5);
        assert_eq!(with[1]["error"]["workspace_names"], json!(["w1"]));
        assert_eq!(with[1]["error"]["first_seen"], "1970-01-01T00:00:00.010Z");
    }

    #[test]
    fn only_the_last_stage_is_open_and_a_merge_never_is() {
        let stage = |at: u32, s: &str, from: &str| {
            format!(r#"{{"kind":"stage","at":{at},"stage":"{s}","cell":"running"{from}}}"#)
        };
        let from = |s: &str| format!(r#","from":"{s}""#);
        let open = |all: &[Record], now: f64| -> Vec<(String, bool, f64)> {
            build(&input(all, now))
                .iter()
                .filter_map(|l| l.get("stage"))
                .map(|s| {
                    (
                        s["stage"].as_str().unwrap().to_owned(),
                        s["open"].as_bool().unwrap(),
                        s["wall_ms"].as_f64().unwrap(),
                    )
                })
                .collect()
        };
        let running = load(&[
            &stage(0, "implement", ""),
            TURN[0],
            &stage(60_000, "ci", &from("implement")),
        ]);
        let merged = load(&[&stage(0, "ci", ""), &stage(10_000, "merged", &from("ci"))]);

        assert_eq!(
            open(&running, 100_000.0),
            [
                ("implement".to_owned(), false, 60_000.0),
                ("ci".to_owned(), true, 40_000.0)
            ]
        );
        assert_eq!(
            open(&merged, 100_000.0).last(),
            Some(&("merged".to_owned(), false, 0.0))
        );
        assert_eq!(
            open(&merged, 10_000.0).last(),
            Some(&("merged".to_owned(), false, 0.0))
        );
    }

    #[test]
    fn cost_needs_prices_and_idle_comes_from_the_caller() {
        let all = load(&TURN);
        let mut it = input(&all, 1.0);
        let unpriced = serde_json::to_string(&build(&it)).unwrap();

        let priced = prices();
        it.prices = Some(&priced);
        it.workspaces[0].idle = Some((9.0, true));
        let lines = build(&it);
        let spans = &lines[1]["resourceSpans"][0]["scopeSpans"][0]["spans"];
        let turn = spans
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == "invoke_agent")
            .unwrap();
        let res = resource(&lines);

        assert!(
            !unpriced.contains("overbridge.cost.usd"),
            "no prices, no cost"
        );
        assert_eq!(
            attr(&turn["attributes"], "overbridge.cost.usd"),
            Some(&json!({"doubleValue": 4.5}))
        );
        assert_eq!(
            attr(&res, "overbridge.cost.usd"),
            Some(&json!({"doubleValue": 4.5}))
        );
        assert_eq!(
            attr(&res, "overbridge.idle.days"),
            Some(&json!({"doubleValue": 9}))
        );
        assert_eq!(
            attr(&res, "overbridge.idle.candidate"),
            Some(&json!({"boolValue": true}))
        );
    }

    #[test]
    fn a_run_that_waited_reports_its_queue_depth_and_cap_wait() {
        let all = load(&[
            r#"{"kind":"check","at":40000,"repo":"app","command":"x","cls":"other","queuedMs":5000,"runMs":10000,"exit":0}"#,
        ]);
        let mut it = input(&all, 1.0);
        it.max_parallel = Some(1.0);
        let lines = build(&it);
        let extra = &lines[1]["results"]["tests"][0]["extra"];

        assert_eq!(extra["queue_ms"], 5000);
        assert_eq!(extra["queue_depth"], 0);
        assert_eq!(extra["cap_wait_ms"], 0);
    }
}
