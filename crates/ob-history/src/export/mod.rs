//! `ob stats export`: the performance history as JSON lines for analysis. The output is byte for byte what `tests/golden/export` holds.
//!
//! Line types, told apart by their top-level key: the manifest (`overbridge_export_version`), an OTLP/JSON `resourceSpans` request per
//! workspace session, a CTRF report per check run, and the `review`, `stage`, `denial`, `error`, `reviewer`, `usage`, `machine` and `limit`
//! lines. The format is documented in `docs/stats-export.md`. Pure: the caller reads the history and hands it over.

use ob_fs::i64_from_f64;
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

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

mod lines;
mod trace;
use lines::{review_lines, reviewer_lines, usage_lines};
use trace::{count, trace_lines};

#[cfg(test)]
mod tests;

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
    let item = i64_from_f64(ms);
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

/// `Math.round`.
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

/// `nano(ms)`: ms as nanoseconds in a string.
fn nano(ms: f64) -> String {
    let total = i128::from(i64_from_f64(js_round(ms)));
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
#[expect(
    clippy::too_many_lines,
    reason = "one attribute per line, in the order the format lists them"
)]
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
    let repo_name = |row: &Value| {
        field(row, "slug")
            .or_else(|| field(row, "repo"))
            .unwrap_or_default()
            .to_owned()
    };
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

/// Every line of an export, manifest first. Pure.
#[must_use]
#[expect(
    clippy::float_cmp,
    reason = "the TypeScript finds a run by `===` on its recorded times"
)]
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
    let mut runs: Vec<Run<'_>> = Vec::new();
    for (ws, records) in &windows {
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
                },
            });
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
            let Record::Check(ch) = rc else { continue };
            let run_start = ch.at - ch.run_ms;
            let me = runs.iter().position(|string| {
                string.ws == ws.ws
                    && string.repo == ch.repo
                    && string.span.end == ch.at
                    && string.span.run_start == run_start
            });
            let wait = me.filter(|_| ch.queued_ms > 0.0).and_then(|idx| {
                let run = spans.get(idx)?;
                let (depth, waited, cap) = wait_facts(&spans, idx, run, input.max_parallel);
                Some((depth, cap, cap.map(|ch| (waited - ch).max(0.0))))
            });
            lines.push(ctrf_report(ws.ws, ch, input.now, input.full_commands, wait));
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
