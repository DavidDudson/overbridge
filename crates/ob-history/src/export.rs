//! `ob stats export`: the performance history as JSON lines for analysis. The output is byte for byte what `tests/golden/export` holds.
//!
//! Line types, told apart by their top-level key: the manifest (`overbridge_export_version`), an OTLP/JSON `resourceSpans` request per
//! workspace session, a CTRF report per check run, and the `review`, `stage`, `denial`, `error`, `reviewer`, `usage`, `machine` and `limit`
//! lines. The format is documented in `docs/stats-export.md`. Pure: the caller reads the history and hands it over.

use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

use crate::num::{js_str, num, to_f64, to_i64};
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
    let item = to_i64(ms);
    let days = item.div_euclid(86_400_000);
    let rest = item.rem_euclid(86_400_000);
    // days to civil date (Howard Hinnant's algorithm)
    let zz = days + 719_468;
    let era = zz.div_euclid(146_097);
    let doe = zz.rem_euclid(146_097);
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
    for second in digest {
        out.push(char::from_digit(u32::from(second >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(second & 15), 16).unwrap_or('0'));
    }
    out.truncate(len);
    out
}

/// `Math.round`.
fn js_round(elem: f64) -> f64 {
    let row = (elem + 0.5).floor();
    if row == 0.0 { 0.0 } else { row }
}

/// `nano(ms)`: ms as nanoseconds in a string.
fn nano(ms: f64) -> String {
    let total = i128::from(to_i64(js_round(ms)));
    (total * 1_000_000).to_string()
}

fn text(string: &str) -> Value {
    Value::String(string.to_owned())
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

    fn str(&mut self, key: &str, val: Option<&str>) -> &mut Self {
        match val {
            Some(val) => self.one(key, json!({"stringValue": val})),
            None => self,
        }
    }

    fn int(&mut self, key: &str, val: Option<f64>) -> &mut Self {
        match val {
            Some(val) => self.one(key, json!({"intValue": js_str(js_round(val))})),
            None => self,
        }
    }

    fn dbl(&mut self, key: &str, val: Option<f64>) -> &mut Self {
        match val {
            Some(val) => self.one(key, json!({"doubleValue": num(val)})),
            None => self,
        }
    }

    fn flag(&mut self, key: &str, val: bool) -> &mut Self {
        self.one(key, json!({"boolValue": val}))
    }

    fn strs(&mut self, key: &str, val: &[String]) -> &mut Self {
        let values: Vec<Value> = val
            .iter()
            .map(|string| json!({"stringValue": string}))
            .collect();
        self.one(key, json!({"arrayValue": {"values": values}}))
    }

    fn ints(&mut self, key: &str, val: &[f64]) -> &mut Self {
        let values: Vec<Value> = val
            .iter()
            .map(|total| json!({"intValue": js_str(*total)}))
            .collect();
        self.one(key, json!({"arrayValue": {"values": values}}))
    }

    fn flags(&mut self, key: &str, val: &[bool]) -> &mut Self {
        let values: Vec<Value> = val
            .iter()
            .map(|second| json!({"boolValue": second}))
            .collect();
        self.one(key, json!({"arrayValue": {"values": values}}))
    }

    fn extend(&mut self, more: Self) -> &mut Self {
        self.0.extend(more.0);
        self
    }
}

fn field<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key).and_then(Value::as_str)
}

fn list<'a>(val: &'a Value, key: &str) -> &'a [Value] {
    val.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn number(val: &Value, key: &str) -> Option<f64> {
    val.get(key).and_then(Value::as_f64)
}

/// The attributes that tie a workspace to its repos, branches, PRs and work items. Arrays line up: entry n of each `overbridge.pr.*` is the same PR.
/// The repo a row names: its slug, else its bare name.
fn repo_name(row: &Value) -> String {
    field(row, "slug")
        .or_else(|| field(row, "repo"))
        .unwrap_or_default()
        .to_owned()
}

/// The repo, repo-name and branch attributes: one entry per repo.
fn repo_attributes(left: &mut At, repos: &[Value]) {
    left.strs(
        "overbridge.repo",
        &repos.iter().map(repo_name).collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.repo.name",
        &repos
            .iter()
            .map(|row| field(row, "repo").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.branch",
        &repos
            .iter()
            .filter_map(|row| {
                field(row, "branch")
                    .filter(|second| !second.is_empty())
                    .map(str::to_owned)
            })
            .collect::<Vec<_>>(),
    );
}

/// The attributes of every PR of the workspace, one array entry per PR.
fn pr_attributes(left: &mut At, prs: &[(&Value, &Value)]) {
    let of_prs = |pick: &dyn Fn(&Value) -> String| -> Vec<String> {
        prs.iter().map(|(_, point)| pick(point)).collect()
    };
    left.ints(
        "overbridge.pr.number",
        &prs.iter()
            .map(|(_, point)| number(point, "number").unwrap_or(f64::NAN))
            .collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.pr.repo",
        &prs.iter()
            .map(|(row, _)| repo_name(row))
            .collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.pr.url",
        &of_prs(&|point| field(point, "url").unwrap_or_default().to_owned()),
    );
    left.strs(
        "overbridge.pr.state",
        &of_prs(&|point| field(point, "state").unwrap_or("unknown").to_owned()),
    );
    left.strs(
        "overbridge.pr.merged_at",
        &of_prs(&|point| field(point, "mergedAt").unwrap_or_default().to_owned()),
    );
    left.strs(
        "overbridge.pr.stack_layer",
        &of_prs(&|point| match point.get("layer") {
            Some(length) if length.is_object() => format!(
                "{}/{}",
                js_str(number(length, "n").unwrap_or(f64::NAN)),
                js_str(number(length, "of").unwrap_or(f64::NAN))
            ),
            _ => String::new(),
        }),
    );
    left.flags(
        "overbridge.pr.claimed",
        &prs.iter()
            .map(|(row, point)| {
                number(row, "claimedPr").is_some_and(|ch| number(point, "number") == Some(ch))
            })
            .collect::<Vec<_>>(),
    );
}

/// The work item attributes and the whole link table as JSON.
fn item_attributes(left: &mut At, links: &Value, items: &[Value]) {
    left.strs(
        "overbridge.item.id",
        &items
            .iter()
            .map(|idx| field(idx, "id").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.item.provider",
        &items
            .iter()
            .map(|idx| field(idx, "provider").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.item.title",
        &items
            .iter()
            .map(|idx| field(idx, "title").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    left.str(
        "overbridge.links.json",
        serde_json::to_string(links).ok().as_deref(),
    );
}

fn link_attributes(links: Option<&Value>, rows: &[Value]) -> At {
    let mut left = At::default();
    let Some(links) = links else {
        return left;
    };
    let repos = list(links, "repos");
    let prs: Vec<(&Value, &Value)> = repos
        .iter()
        .flat_map(|row| list(row, "prs").iter().map(move |point| (row, point)))
        .collect();
    let items = list(links, "items");
    let of_prs = |pick: &dyn Fn(&Value) -> String| -> Vec<String> {
        prs.iter().map(|(_, point)| pick(point)).collect()
    };
    let times = |left: &mut At, key: &str, field_name: &str| {
        if !rows.is_empty() {
            left.strs(
                key,
                &of_prs(&|point| field(point, field_name).unwrap_or_default().to_owned()),
            );
        }
    };
    let named = |left: &mut At, key: &str, pick: &str| {
        if !rows.is_empty() {
            let val: Vec<f64> = (0..prs.len())
                .map(|idx| {
                    rows.get(idx)
                        .and_then(|row| number(row, pick))
                        .unwrap_or(-1.0)
                })
                .collect();
            left.ints(key, &val);
        }
    };

    repo_attributes(&mut left, repos);
    pr_attributes(&mut left, &prs);
    item_attributes(&mut left, links, items);
    times(&mut left, "overbridge.pr.created_at", "createdAt");
    times(&mut left, "overbridge.pr.ready_at", "readyAt");
    times(&mut left, "overbridge.pr.first_green_at", "firstGreenAt");
    times(&mut left, "overbridge.pr.first_review_at", "firstReviewAt");
    times(&mut left, "overbridge.pr.approved_at", "approvedAt");
    times(&mut left, "overbridge.pr.first_commit_at", "firstCommitAt");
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
        named(&mut left, key, pick);
    }
    if !rows.is_empty() {
        let costs: Vec<String> = (0..prs.len())
            .map(|idx| {
                rows.get(idx)
                    .and_then(|row| number(row, "costUsd"))
                    .map_or_else(String::new, js_str)
            })
            .collect();
        left.strs("overbridge.pr.cost_usd", &costs);
    }
    if let Some(ch) = prs::cycle(links) {
        let strs_of = |key_x: &str| -> Option<String> {
            ch.get(key_x).and_then(Value::as_str).map(str::to_owned)
        };
        let ids: Vec<String> =
            ch.get("items")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |length| {
                    length
                        .iter()
                        .filter_map(|val| val.as_str().map(str::to_owned))
                        .collect()
                });
        left.strs("overbridge.cycle.item.id", &ids);
        left.str(
            "overbridge.cycle.created_at",
            strs_of("createdAt").as_deref(),
        );
        left.str(
            "overbridge.cycle.first_commit_at",
            strs_of("firstCommitAt").as_deref(),
        );
        left.str(
            "overbridge.cycle.pr_opened_at",
            strs_of("prOpenedAt").as_deref(),
        );
        left.str("overbridge.cycle.merged_at", strs_of("mergedAt").as_deref());
        let ms = |key_x: &str| ch.get(key_x).and_then(Value::as_f64);
        left.int("overbridge.cycle.to_first_commit_ms", ms("toFirstCommitMs"));
        left.int("overbridge.cycle.to_pr_ms", ms("toPrMs"));
        left.int("overbridge.cycle.to_merge_ms", ms("toMergeMs"));
        left.int("overbridge.cycle.total_ms", ms("totalMs"));
    }
    left
}

/// The model with the most calls, ties by name.
fn top_model(models: &Ordered<f64>) -> Option<&str> {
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

fn model_counts(user: &Usage) -> Vec<String> {
    user.models
        .iter()
        .map(|(table, total)| format!("{table}={}", js_str(*total)))
        .collect()
}

/// A turn's tokens per model as one JSON string, since OTLP attributes cannot nest.
fn by_model_json(user: &Usage) -> Option<String> {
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

fn cache_hit_rate(user: &Usage) -> Option<f64> {
    let all = context_of(&user.tokens);
    (all > 0.0).then(|| user.tokens.cache_read / all)
}

fn wait_kind(key_x: WaitKind) -> &'static str {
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

fn wait_span(
    trace: &str,
    ws: &str,
    session: &str,
    weight: &WaitSpan,
    total: usize,
    parent: Option<&str>,
) -> SpanOut {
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
fn turn_attributes(ws: &str, session: &str, item: &TurnRow) -> At {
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
    for (total, ch) in item.calls.iter().enumerate() {
        calls.push(call_span(&ctx, ch, total, &mut given));
    }

    let mut out = Vec::new();
    if let Some(second) = &item.before {
        out.push(wait_span(trace, ws, session, second, 0, None).json());
    }
    out.push(turn.json());
    out.extend(calls.into_iter().map(SpanOut::json));
    for (total, weight) in item.waits.iter().enumerate() {
        out.push(wait_span(trace, ws, session, weight, total + 1, Some(&turn_id)).json());
    }
    out
}

/// What every tool-call span of one turn shares.
struct TurnCtx<'a> {
    trace: &'a str,
    turn_id: &'a str,
    user: Option<&'a Usage>,
    cost: Option<f64>,
    skills: &'a [&'a str],
    id: &'a dyn Fn(&str, f64, usize) -> String,
}

fn call_span<'a>(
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

fn count(total: usize) -> f64 {
    to_f64(total)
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

/// The OTLP request lines for one workspace: a trace per session.
fn trace_lines(weight: &Workspace<'_>, records: &[&Record], prices: Option<&Prices>) -> Vec<Value> {
    let folded = fold_rows(records, prices);
    let (turns, summary) = (&folded.turns, &folded.summary);

    let mut sessions: Vec<(String, Vec<&TurnRow>)> = Vec::new();
    for item in turns {
        let key_x = key_of(item);
        match sessions.iter_mut().find(|(string, _)| *string == key_x) {
            Some((_, list)) => list.push(item),
            None => sessions.push((key_x, vec![item])),
        }
    }
    // a compaction or subagent belongs to the session of the turn that started before it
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
    let mut extra: Vec<(String, Vec<&CompactionRow>, Vec<&SubagentRow>)> = Vec::new();
    let mut bucket = |key_x: String| -> usize {
        if let Some(idx) = extra.iter().position(|(string, _, _)| *string == key_x) {
            idx
        } else {
            extra.push((key_x, Vec::new(), Vec::new()));
            extra.len() - 1
        }
    };
    let mut place_c: Vec<(usize, &CompactionRow)> = Vec::new();
    for ch in &folded.compactions {
        place_c.push((bucket(session_at(ch.at, ch.session.as_deref())), ch));
    }
    let mut place_s: Vec<(usize, &SubagentRow)> = Vec::new();
    for string in &folded.subagents {
        place_s.push((bucket(session_at(string.end, None)), string));
    }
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

/// A run of `overbridge check` with the workspace it came from, for the queue facts of the export.
struct Run<'a> {
    ws: &'a str,
    repo: &'a str,
    span: Span<'a>,
}

/// CTRF's status for a check run: a killed run is neither a pass nor a failure of the command.
fn ctrf_status(row: &Check) -> &'static str {
    if row.killed == Some(true) {
        "other"
    } else if check_failed(row) {
        "failed"
    } else {
        "passed"
    }
}

fn ctrf_report(
    ws: &str,
    row: &Check,
    now: f64,
    full: bool,
    wait: Option<(f64, Option<f64>, Option<f64>)>,
) -> Value {
    let status = ctrf_status(row);
    let start = row.at - row.run_ms;
    let mut extra = Map::new();
    extra.insert("cls".to_owned(), text(&row.cls));
    let command = if full {
        row.full.as_deref().unwrap_or(&row.command)
    } else {
        &row.command
    };
    extra.insert("command".to_owned(), text(command));
    extra.insert("exit".to_owned(), num(row.exit));
    extra.insert("queue_ms".to_owned(), num(row.queued_ms));
    extra.insert("killed".to_owned(), Value::Bool(row.killed == Some(true)));
    if let Some((depth, cap, gate)) = wait {
        extra.insert("queue_depth".to_owned(), num(depth));
        if let Some(ch) = cap {
            extra.insert("cap_wait_ms".to_owned(), num(ch));
        }
        if let Some(grp) = gate {
            extra.insert("gate_wait_ms".to_owned(), num(grp));
        }
    }
    if let Some(nx) = &row.nx {
        extra.insert("nx_hit".to_owned(), num(nx.hit));
        extra.insert("nx_miss".to_owned(), num(nx.miss));
        extra.insert("nx_replay".to_owned(), num(nx.replay));
        if let Some(string) = nx.startup_ms {
            extra.insert("nx_startup_ms".to_owned(), num(string));
        }
        if let Some(data) = nx.daemon {
            extra.insert("nx_daemon".to_owned(), Value::Bool(data));
        }
    }
    let hours = hex(
        &format!("{ws}|check|{}|{}|{}", js_str(row.at), row.repo, row.command),
        32,
    );
    let id = format!(
        "{}-{}-{}-{}-{}",
        hours.get(0..8).unwrap_or_default(),
        hours.get(8..12).unwrap_or_default(),
        hours.get(12..16).unwrap_or_default(),
        hours.get(16..20).unwrap_or_default(),
        hours.get(20..32).unwrap_or_default()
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
                "stop": num(row.at),
            },
            "tests": [{
                "name": row.group.as_deref().unwrap_or(&row.command),
                "status": status,
                "duration": num(row.run_ms),
                "suite": row.repo,
                "extra": Value::Object(extra),
            }],
            "extra": {"workspace": ws, "repo": row.repo, "queue_ms": num(row.queued_ms)},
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
        .map(|(idx, sp)| {
            let string = &sp.stats;
            let mut table = Map::new();
            let mut put = |key_x: &str, val: Value| {
                table.insert(key_x.to_owned(), val);
            };
            put("workspace", text(ws));
            put("stage", text(sp.stage));
            put("entry", num(count(sp.entry)));
            put("start", Value::String(iso(sp.start)));
            put("end", Value::String(iso(sp.end)));
            put(
                "open",
                Value::Bool(idx == last && sp.end >= now && sp.stage != "merged"),
            );
            for (key_x, val) in [
                ("wall_ms", string.wall_ms),
                ("turns", string.turns),
                ("turn_ms", string.turn_ms),
                ("model_ms", string.model_ms),
                ("tool_ms", string.tool_ms),
                ("permission_ms", string.permission_ms),
                ("question_ms", string.question_ms),
                ("idle_ms", string.idle_ms),
                ("away_ms", string.away_ms),
                ("external_wait_ms", string.external_wait_ms),
                ("tool_calls", string.tool_calls),
                ("input_tokens", string.input_tokens),
                ("output_tokens", string.output_tokens),
                ("cache_read_tokens", string.cache_read_tokens),
                ("cache_creation_tokens", string.cache_create_tokens),
                ("unpriced_turns", string.unpriced_turns),
                ("checks", string.checks),
                ("check_failures", string.check_failures),
                ("check_queue_ms", string.check_queue_ms),
                ("check_run_ms", string.check_run_ms),
                ("subagents", string.subagents),
                ("subagent_tokens", string.subagent_tokens),
            ] {
                put(key_x, num(val));
            }
            if string.priced_turns > 0.0 {
                put("cost_usd", num(string.cost_usd));
            }
            if string.priced_subagents > 0.0 {
                put("subagent_cost_usd", num(string.subagent_cost_usd));
            }
            if let Some(grp) = group_of(sp.stage) {
                put("group", text(grp));
            }
            if let Some(file) = sp.from {
                put("from", text(file));
            }
            if let Some(ch) = sp.cell {
                put("cell", text(ch));
            }
            json!({"stage": Value::Object(table)})
        })
        .collect()
}

fn denial_lines(within: &[WsRecords<'_>]) -> Vec<Value> {
    let rows = reclaims::denials(within);
    rows.as_array().map_or_else(Vec::new, |rows| {
        rows.iter()
            .map(|row| {
                let names: Vec<Value> = list(row, "workspaces").to_vec();
                json!({"denial": {
                    "source": row.get("source"),
                    "rule": row.get("rule"),
                    "reason": row.get("reason"),
                    "count": row.get("count"),
                    "workspaces": names.len(),
                    "workspace_names": names,
                    "tools": row.get("tools"),
                    "command_classes": row.get("commandClasses"),
                    "first_seen": iso(number(row, "firstAt").unwrap_or(0.0)),
                    "last_seen": iso(number(row, "lastAt").unwrap_or(0.0)),
                }})
            })
            .collect()
    })
}

fn error_lines(records: &[Record], since: f64) -> Vec<Value> {
    let rows = reclaims::errors(records, since);
    rows.as_array().map_or_else(Vec::new, |rows| {
        rows.iter()
            .map(|row| {
                let names: Vec<Value> = list(row, "workspaces").to_vec();
                let mut table = Map::new();
                let mut put = |key_x: &str, val: Value| {
                    table.insert(key_x.to_owned(), val);
                };
                put(
                    "component",
                    row.get("component").cloned().unwrap_or(Value::Null),
                );
                put(
                    "message",
                    row.get("message").cloned().unwrap_or(Value::Null),
                );
                put("fingerprint", row.get("fp").cloned().unwrap_or(Value::Null));
                put("count", row.get("count").cloned().unwrap_or(Value::Null));
                put(
                    "first_seen",
                    Value::String(iso(number(row, "firstAt").unwrap_or(0.0))),
                );
                put(
                    "last_seen",
                    Value::String(iso(number(row, "lastAt").unwrap_or(0.0))),
                );
                put("workspaces", json!(names.len()));
                put("workspace_names", Value::Array(names));
                put(
                    "fatal",
                    row.get("fatal").cloned().unwrap_or(Value::Bool(false)),
                );
                for (key_x, from) in [("build", "build"), ("frame", "frame"), ("stack", "stack")] {
                    if let Some(val) = field(row, from).filter(|string| !string.is_empty()) {
                        put(key_x, text(val));
                    }
                }
                json!({"error": Value::Object(table)})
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
        .map(|table| {
            let found = |key_x: &str| {
                table
                    .get("found")
                    .and_then(|file| file.get(key_x))
                    .cloned()
                    .unwrap_or(Value::Null)
            };
            let mut out = Map::new();
            let mut put = |key_x: &str, val: Value| {
                out.insert(key_x.to_owned(), val);
            };
            let get = |key_x: &str| table.get(key_x).cloned().unwrap_or(Value::Null);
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
                if let Some(val) = table.get(from) {
                    put(to, val.clone());
                }
            }
            json!({"reviewer": Value::Object(out)})
        })
        .collect()
}

/// `Math.round(n * 100) / 100`.
fn round2(total: f64) -> f64 {
    js_round(total * 100.0) / 100.0
}

fn stat(string: Option<&Value>) -> Value {
    let get = |key_x: &str| {
        string
            .and_then(|string| number(string, key_x))
            .map_or(Value::Null, |total| num(round2(total)))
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
    rows.sort_by(|left, second| {
        locale_cmp(
            field(left, "ws").unwrap_or_default(),
            field(second, "ws").unwrap_or_default(),
        )
    });
    for row in &rows {
        out.push(json!({"usage": {
            "workspace": row.get("ws"),
            "samples": row.get("samples"),
            "covered_ms": row.get("coveredMs"),
            "memory_kb": stat(row.get("memKb")),
            "cpu_percent": stat(row.get("cpu")),
            "processes_max": row.get("procsMax"),
            "last_seen": iso(number(row, "lastAt").unwrap_or(0.0)),
        }}));
    }

    if let Some(view) = series::machine_view(series, from, now, gap_ms)
        && let Some(string) = view.get("stats")
    {
        let mut table = Map::new();
        let mut put = |key_x: &str, val: Value| {
            table.insert(key_x.to_owned(), val);
        };
        let get = |key_x: &str| string.get(key_x).cloned().unwrap_or(Value::Null);
        put("samples", get("samples"));
        put("covered_ms", get("coveredMs"));
        put("pressure_ms", get("pressureMs"));
        if string.get("cpu").is_some() {
            put("cpu_percent", stat(string.get("cpu")));
        }
        if string.get("load1").is_some() {
            put("load1", stat(string.get("load1")));
        }
        put("memory_used_percent", stat(string.get("memUsedPercent")));
        put("swap_used_percent", stat(string.get("swapUsedPercent")));
        put("memory_available_min_kb", get("memAvailMinKb"));
        let last = string.get("last").unwrap_or(&Value::Null);
        put(
            "memory_total_kb",
            last.get("memTotalKb").cloned().unwrap_or(Value::Null),
        );
        put(
            "last_seen",
            Value::String(iso(number(last, "at").unwrap_or(0.0))),
        );
        out.push(json!({"machine": Value::Object(table)}));
    }

    for (weekly, name) in [(false, "session"), (true, "weekly")] {
        let Some(string) = series::export_limit(series, weekly, from, now, gap_ms) else {
            continue;
        };
        let last = string.get("last").unwrap_or(&Value::Null);
        let mut table = Map::new();
        let mut put = |key_x: &str, val: Value| {
            table.insert(key_x.to_owned(), val);
        };
        let get = |key_x: &str| string.get(key_x).cloned().unwrap_or(Value::Null);
        put("window", text(name));
        put("samples", get("samples"));
        put("covered_ms", get("coveredMs"));
        put("percent_used", stat(string.get("pct")));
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
            if let Some(val) = string.get(from_key) {
                put(to, val.clone());
            }
        }
        put("hits_limit", get("hitsLimit"));
        put(
            "last_seen",
            Value::String(iso(number(last, "at").unwrap_or(0.0))),
        );
        out.push(json!({"limit": Value::Object(table)}));
    }
    out
}

fn review_lines(ws: &str, records: &[&Record], prices: Option<&Prices>) -> Vec<Value> {
    reviews::enriched(records, prices)
        .into_iter()
        .map(|rec| {
            let mut table = Map::new();
            table.insert("workspace".to_owned(), text(ws));
            table.insert(
                "time".to_owned(),
                Value::String(iso(number(&rec, "at").unwrap_or(0.0))),
            );
            if let Value::Object(map) = rec {
                for (key_x, val) in map {
                    if key_x != "kind" && key_x != "at" {
                        table.insert(key_x, val);
                    }
                }
            }
            json!({"review": Value::Object(table)})
        })
        .collect()
}

/// Whether two recorded times are equal, as the TypeScript's `===` finds a run by them.
fn same_time(left: f64, right: f64) -> bool {
    left.partial_cmp(&right) == Some(std::cmp::Ordering::Equal)
}

/// Every line of an export, manifest first. Pure.
#[must_use]
pub fn build(input: &Input<'_>) -> Vec<Value> {
    let from = input.since.unwrap_or(0.0);
    let prices = input.prices;
    let windows: Vec<(&Workspace<'_>, Vec<&Record>)> = input
        .workspaces
        .iter()
        .map(|ws| (ws, ws.all.iter().filter(|rc| rc.at() >= from).collect()))
        .collect();

    let mut manifest = Map::new();
    manifest.insert("overbridge_export_version".to_owned(), num(EXPORT_VERSION));
    manifest.insert("type".to_owned(), text("manifest"));
    manifest.insert("exported_at".to_owned(), Value::String(iso(input.now)));
    manifest.insert(
        "workspaces".to_owned(),
        Value::Array(input.workspaces.iter().map(|ws| text(ws.ws)).collect()),
    );
    if let Some(string) = input.since {
        manifest.insert("since".to_owned(), Value::String(iso(string)));
    }
    if let Some(grp) = input.generator.filter(|grp| !grp.is_empty()) {
        manifest.insert("generator".to_owned(), text(grp));
    }
    let mut lines = vec![Value::Object(manifest)];

    // every workspace's runs share one queue, so depth and waits are read across all of them
    let mut runs: Vec<Run<'_>> = Vec::new();
    for (ws, records) in &windows {
        for rc in records {
            if let Record::Check(ch) = rc {
                let run_start = ch.at - ch.run_ms;
                runs.push(Run {
                    ws: ws.ws,
                    repo: &ch.repo,
                    span: Span {
                        start: run_start - ch.queued_ms,
                        run_start,
                        end: ch.at,
                        waits: ch.waits_ms.as_ref(),
                    },
                });
            }
        }
    }
    let spans: Vec<Span<'_>> = runs
        .iter()
        .map(|rc| Span {
            start: rc.span.start,
            run_start: rc.span.run_start,
            end: rc.span.end,
            waits: rc.span.waits,
        })
        .collect();

    for (ws, records) in &windows {
        lines.extend(trace_lines(ws, records, prices));
        for rc in records {
            if let Record::Check(ch) = rc {
                let run_start = ch.at - ch.run_ms;
                let me = runs.iter().position(|string| {
                    string.ws == ws.ws
                        && string.repo == ch.repo
                        && same_time(string.span.end, ch.at)
                        && same_time(string.span.run_start, run_start)
                });
                let wait = me.filter(|_| ch.queued_ms > 0.0).and_then(|idx| {
                    let run = spans.get(idx)?;
                    let (depth, waited, cap) = wait_facts(&spans, idx, run, input.max_parallel);
                    Some((depth, cap, cap.map(|ch| (waited - ch).max(0.0))))
                });
                lines.push(ctrf_report(ws.ws, ch, input.now, input.full_commands, wait));
            }
        }
        lines.extend(review_lines(ws.ws, records, prices));
        let whole: Vec<&Record> = ws.all.iter().collect();
        lines.extend(stage_lines(ws.ws, &whole, input.now, from, prices));
    }

    let within: Vec<WsRecords<'_>> = windows
        .iter()
        .map(|(ws, records)| WsRecords {
            ws: ws.ws,
            records: records.clone(),
        })
        .collect();
    lines.extend(denial_lines(&within));
    if let Some(errors) = input.errors {
        lines.extend(error_lines(errors, from));
    }
    let named: Vec<(&str, Vec<&Record>)> =
        windows.iter().map(|(ws, rc)| (ws.ws, rc.clone())).collect();
    lines.extend(reviewer_lines(&named, prices));
    if let Some((series, gap)) = input.usage {
        lines.extend(usage_lines(series, input.now, input.since, gap));
    }
    lines
}

/// `lastTurnAt`: when the newest prompt or stop was recorded.
fn last_turn_at(all: &[Record]) -> Option<f64> {
    all.iter()
        .filter_map(|row| match row {
            Record::Claude(ch) if ch.event == "Stop" || ch.event == "UserPromptSubmit" => {
                Some(ch.at)
            }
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
            .and_then(|length| field(length, "created"))
            .filter(|ch| !ch.is_empty())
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
            .filter_map(|length| length.as_object()?.keys().next().cloned())
            .collect()
    }

    fn attr<'a>(attributes: &'a Value, key: &str) -> Option<&'a Value> {
        attributes
            .as_array()?
            .iter()
            .find(|left| left["key"] == key)
            .map(|left| &left["value"])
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
            .find(|length| length.get("resourceSpans").is_some())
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
                .filter(|length| length.get("denial").is_some())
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
        let stage = |at: u32, string: &str, from: &str| {
            format!(r#"{{"kind":"stage","at":{at},"stage":"{string}","cell":"running"{from}}}"#)
        };
        let from = |string: &str| format!(r#","from":"{string}""#);
        let open = |all: &[Record], now: f64| -> Vec<(String, bool, f64)> {
            build(&input(all, now))
                .iter()
                .filter_map(|length| length.get("stage"))
                .map(|string| {
                    (
                        string["stage"].as_str().unwrap().to_owned(),
                        string["open"].as_bool().unwrap(),
                        string["wall_ms"].as_f64().unwrap(),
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
            .find(|string| string["name"] == "invoke_agent")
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
