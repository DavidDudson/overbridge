//! `ob stats export`: the performance history as JSON lines for analysis. The output is byte for byte what `tests/golden/export` holds.
//!
//! Line types, told apart by their top-level key: the manifest (`overbridge_export_version`), an OTLP/JSON `resourceSpans` request per
//! workspace session, a CTRF report per check run, and the `review`, `stage`, `denial`, `error`, `reviewer`, `usage`, `machine` and `limit`
//! lines. The format is documented in `docs/stats-export.md`. Pure: the caller reads the history and hands it over.

use ob_table::Outcome;
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeSet, HashSet};

use crate::attempts;

use crate::asked::Turns;
use crate::num::{js_str, num, to_i64};
use crate::pressure::{Span, wait_facts};
use crate::prices::Prices;
use crate::reclaims::{self, locale_cmp};
use crate::record::{Check, CheckReuse, Record, WsRecords};
use crate::review_report;
use crate::reviews;
use crate::series::{self, Series};
use crate::stages;
use crate::summary::{CompactionRow, SubagentRow, TurnRow, check_failed, check_gave_up, fold_rows};
mod links;
mod spans;

use links::{field, link_attributes, list, number};
use spans::{compaction_span, count, key_of, subagent_span, turn_spans};
#[cfg(test)]
mod tests;

use crate::{prs, store};

/// Format version in the manifest.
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

/// What `build` reads.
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
    /// As [`crate::deps::Deps::listed`].
    pub listed: Option<&'a BTreeSet<String>>,
    /// The usage series and the longest gap a sample covers.
    pub usage: Option<(&'a Series, f64)>,
    /// The engine's error records.
    pub errors: Option<&'a [Record]>,
}

/// `ms` as an ISO 8601 UTC time with milliseconds.
#[must_use]
pub fn iso(ms: f64) -> String {
    let item = to_i64(ms);
    let days = item.div_euclid(86_400_000);
    let rest = item.rem_euclid(86_400_000);
    // days to civil date (Howard Hinnant's algorithm)
    let (year, month, day) = civil_from_days(days);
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

/// Rounds halves up, as JavaScript `Math.round` does.
fn js_round(elem: f64) -> f64 {
    let row = (elem + 0.5).floor();
    if row == 0.0 { 0.0 } else { row }
}

/// The civil `(year, month, day)` of a day count since the epoch (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let zz = days.saturating_add(719_468);
    let era = zz.div_euclid(146_097);
    let doe = zz.rem_euclid(146_097);
    let yoe = doe
        .saturating_sub(doe / 1460)
        .saturating_add(doe / 36_524)
        .saturating_sub(doe / 146_096)
        / 365;
    let doy = doe.saturating_sub(
        yoe.saturating_mul(365)
            .saturating_add(yoe / 4)
            .saturating_sub(yoe / 100),
    );
    let mp = doy.saturating_mul(5).saturating_add(2) / 153;
    let day = doy
        .saturating_sub(mp.saturating_mul(153).saturating_add(2) / 5)
        .saturating_add(1);
    let month = if mp < 10 {
        mp.saturating_add(3)
    } else {
        mp.saturating_sub(9)
    };
    let year = yoe
        .saturating_add(era.saturating_mul(400))
        .saturating_add(i64::from(month <= 2));
    (year, month, day)
}

/// `ms` as nanoseconds in a string.
fn nano(ms: f64) -> String {
    let total = i128::from(to_i64(js_round(ms)));
    total.saturating_mul(1_000_000).to_string()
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
                crate::num::last_index(&extra)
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
fn trace_lines(weight: &Workspace<'_>, records: &[&Record], prices: Option<&Prices>) -> Vec<Value> {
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

/// A run of `overbridge check` with the workspace it came from, for the queue facts of the export.
struct Run<'a> {
    ws: &'a str,
    repo: &'a str,
    span: Span<'a>,
}

/// CTRF's status for a check run: a killed run, or one the queue gave up on, is neither a pass nor a failure of the command.
fn ctrf_status(row: &Check) -> &'static str {
    if row.killed == Some(true) || check_gave_up(row) {
        "other"
    } else if check_failed(row) {
        "failed"
    } else {
        "passed"
    }
}

/// What a report joins to its run from other records.
#[derive(Clone, Copy)]
struct Joined<'a> {
    /// Queue depth, cap wait and gate wait, for a run that queued.
    wait: Option<(f64, Option<f64>, Option<f64>)>,
    turn_category: Option<&'a str>,
    /// It came after a failed run of the same command.
    rerun: bool,
    /// Its command both failed and passed on its tree.
    flaky: bool,
}

/// How the run was asked for, as far as it was recorded.
fn insert_how_run(extra: &mut Map<String, Value>, row: &Check, turn_category: Option<&str>) {
    if let Some(mode) = &row.mode {
        extra.insert("run_mode".to_owned(), text(mode));
        extra.insert(
            "detached".to_owned(),
            Value::Bool(row.detached == Some(true)),
        );
    }

    if let Some(category) = turn_category {
        extra.insert("turn_category".to_owned(), text(category));
    }
}

fn insert_nx(extra: &mut Map<String, Value>, row: &Check) {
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
}

fn ctrf_extra(row: &Check, full: bool, joined: &Joined<'_>) -> Map<String, Value> {
    let mut extra = Map::new();
    extra.insert("cls".to_owned(), text(&row.cls));
    let command = if full {
        row.full.as_deref().unwrap_or(&row.command)
    } else {
        &row.command
    };
    extra.insert("command".to_owned(), text(command));
    extra.insert("exit".to_owned(), num(row.exit));
    let outcome = Outcome::of(to_i64(row.exit), row.killed == Some(true));
    extra.insert("outcome".to_owned(), text(outcome.name()));
    extra.insert("queue_ms".to_owned(), num(row.queued_ms));
    extra.insert("killed".to_owned(), Value::Bool(row.killed == Some(true)));
    insert_how_run(&mut extra, row, joined.turn_category);
    if let Some((depth, cap, gate)) = joined.wait {
        extra.insert("queue_depth".to_owned(), num(depth));
        if let Some(ch) = cap {
            extra.insert("cap_wait_ms".to_owned(), num(ch));
        }
        if let Some(grp) = gate {
            extra.insert("gate_wait_ms".to_owned(), num(grp));
        }
    }
    if let Some(reason) = &row.reason {
        extra.insert("reason".to_owned(), text(reason));
    }
    if let Some(count) = row.failed_tests {
        extra.insert("failed_tests".to_owned(), num(f64::from(count)));
    }
    insert_nx(&mut extra, row);
    if joined.rerun {
        extra.insert("rerun".to_owned(), Value::Bool(true));
    }
    extra
}

fn ctrf_report(ws: &str, row: &Check, now: f64, full: bool, joined: Joined<'_>) -> Value {
    let status = ctrf_status(row);
    let start = row.at - row.run_ms;
    envelope(&Report {
        ws,
        seed: format!("{ws}|check|{}|{}|{}", js_str(row.at), row.repo, row.command),
        now,
        status,
        start,
        stop: row.at,
        name: row.group.as_deref().unwrap_or(&row.command),
        repo: &row.repo,
        duration: row.run_ms,
        queued: row.queued_ms,
        extra: ctrf_extra(row, full, &joined),
        flaky: joined.flaky,
    })
}

/// A check answered from a store: no command ran, so it counts as neither passed nor failed.
fn reuse_report(ws: &str, row: &CheckReuse, now: f64, full: bool) -> Value {
    let outcome = if row.outcome == "replayed" {
        Outcome::Replayed
    } else {
        Outcome::Reused
    };
    let command = if full {
        row.full.as_deref().unwrap_or(&row.command)
    } else {
        &row.command
    };
    let exit = f64::from(u8::from(outcome == Outcome::Replayed));
    let extra = Map::from_iter([
        ("cls".to_owned(), text(&row.cls)),
        ("command".to_owned(), text(command)),
        ("exit".to_owned(), num(exit)),
        ("outcome".to_owned(), text(outcome.name())),
        ("queue_ms".to_owned(), num(0.0)),
        ("killed".to_owned(), Value::Bool(false)),
    ]);
    envelope(&Report {
        ws,
        seed: format!(
            "{ws}|check-reuse|{}|{}|{}",
            js_str(row.at),
            row.repo,
            row.command
        ),
        now,
        status: "other",
        start: row.at,
        stop: row.at,
        name: row.group.as_deref().unwrap_or(&row.command),
        repo: &row.repo,
        duration: 0.0,
        queued: 0.0,
        extra,
        flaky: false,
    })
}

/// What one CTRF report holds; `seed` names the call, so its id is the same on every export.
struct Report<'a> {
    ws: &'a str,
    seed: String,
    now: f64,
    status: &'a str,
    start: f64,
    stop: f64,
    name: &'a str,
    repo: &'a str,
    duration: f64,
    queued: f64,
    extra: Map<String, Value>,
    flaky: bool,
}

fn envelope(report: &Report<'_>) -> Value {
    let status = report.status;
    let hours = hex(&report.seed, 32);
    let id = format!(
        "{}-{}-{}-{}-{}",
        hours.get(0..8).unwrap_or_default(),
        hours.get(8..12).unwrap_or_default(),
        hours.get(12..16).unwrap_or_default(),
        hours.get(16..20).unwrap_or_default(),
        hours.get(20..32).unwrap_or_default()
    );
    let mut test = json!({
        "name": report.name,
        "status": status,
        "duration": num(report.duration),
        "suite": report.repo,
        "extra": Value::Object(report.extra.clone()),
    });
    if report.flaky
        && let Some(test) = test.as_object_mut()
    {
        test.insert("flaky".to_owned(), Value::Bool(true));
    }
    json!({
        "reportFormat": "CTRF",
        "specVersion": "0.0.0",
        "reportId": id,
        "timestamp": iso(report.now),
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
                "start": num(report.start),
                "stop": num(report.stop),
            },
            "tests": [test],
            "extra": {"workspace": report.ws, "repo": report.repo, "queue_ms": num(report.queued)},
        },
    })
}

/// The group of a known stage.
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
    listed: bool,
) -> Vec<Value> {
    let spans = stages::export_spans(all, now, since, prices, listed);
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
                Value::Bool(listed && idx == last && sp.end >= now && sp.stage != "merged"),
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
                ("subagent_cache_tokens", string.subagent_cache_tokens),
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
    rows.as_array()
        .map_or_else(Vec::new, |rows| rows.iter().map(error_line).collect())
}

fn error_line(row: &Value) -> Value {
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
}

/// The manifest line: version, export time, workspaces, and the optional window start and generator.
fn manifest_line(input: &Input<'_>) -> Value {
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

    Value::Object(manifest)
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

/// Two decimals, halves rounded up.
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

/// A `usage` line per workspace with samples, the `machine` line, a `limit` line per window.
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
        .map(|rec| review_line(ws, rec))
        .collect()
}

fn review_line(ws: &str, rec: Value) -> Value {
    let mut table = Map::new();
    table.insert("workspace".to_owned(), text(ws));
    table.insert(
        "time".to_owned(),
        Value::String(iso(number(&rec, "at").unwrap_or(0.0))),
    );
    let Value::Object(map) = rec else {
        return json!({"review": Value::Object(table)});
    };
    for (key_x, val) in map
        .into_iter()
        .filter(|(key_x, _)| key_x != "kind" && key_x != "at")
    {
        table.insert(key_x, val);
    }
    json!({"review": Value::Object(table)})
}

/// Whether two recorded times are exactly equal, to find a run by them.
fn same_time(left: f64, right: f64) -> bool {
    left.partial_cmp(&right) == Some(std::cmp::Ordering::Equal)
}

fn queue_runs<'a>(windows: &[(&Workspace<'a>, Vec<&'a Record>)]) -> Vec<Run<'a>> {
    let mut runs: Vec<Run<'_>> = Vec::new();
    for (ws, records) in windows {
        for rc in records {
            let Record::Check(ch) = rc else { continue };
            let run_start = ch.at - ch.run_ms;
            runs.push(Run {
                ws: ws.ws,
                repo: &ch.repo,
                span: Span {
                    start: run_start - ch.queued_ms,
                    run_start,
                    end: ch.at,
                    waits: ch.waits_ms.as_ref(),
                    head: None,
                },
            });
        }
    }
    runs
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

    let mut lines = vec![manifest_line(input)];

    // every workspace's runs share one queue, so depth and waits are read across all of them
    let runs = queue_runs(&windows);
    let spans: Vec<Span<'_>> = runs
        .iter()
        .map(|rc| Span {
            start: rc.span.start,
            run_start: rc.span.run_start,
            end: rc.span.end,
            waits: rc.span.waits,
            head: None,
        })
        .collect();

    let flaky = attempts::flaky(
        input
            .workspaces
            .iter()
            .flat_map(|ws| attempts::runs(ws.all)),
    );

    for (ws, records) in &windows {
        lines.extend(trace_lines(ws, records, prices));
        let reruns: HashSet<*const Check> =
            attempts::reruns(&attempts::runs(ws.all), attempts::command_key)
                .into_iter()
                .map(std::ptr::from_ref)
                .collect();
        let turns = Turns::of(ws.all.iter());
        for rc in records {
            if let Record::CheckReuse(hit) = rc {
                lines.push(reuse_report(ws.ws, hit, input.now, input.full_commands));
            }
            let Record::Check(ch) = rc else { continue };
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
            let joined = Joined {
                wait,
                turn_category: (!turns.is_empty()).then(|| turns.category(ch)),
                rerun: reruns.contains(&std::ptr::from_ref(&**ch)),
                flaky: attempts::tree_key(ch).is_some_and(|key| flaky.contains(&key)),
            };
            lines.push(ctrf_report(
                ws.ws,
                ch,
                input.now,
                input.full_commands,
                joined,
            ));
        }
        lines.extend(review_lines(ws.ws, records, prices));
        let whole: Vec<&Record> = ws.all.iter().collect();
        let listed = input.listed.is_none_or(|names| names.contains(ws.ws));
        lines.extend(stage_lines(ws.ws, &whole, input.now, from, prices, listed));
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

/// When the newest prompt or stop was recorded.
fn last_turn_at(all: &[Record]) -> Option<f64> {
    all.iter()
        .filter_map(|row| {
            if let Record::Claude(ch) = row
                && (ch.event == "Stop" || ch.event == "UserPromptSubmit")
            {
                Some(ch.at)
            } else {
                None
            }
        })
        .reduce(f64::max)
}

/// The idle days of a workspace and whether it is an icebox candidate.
///
/// It counts from its last turn (or, with none, its creation) in the whole history,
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

/// Every workspace in `meta/history`, each with its whole history.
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
