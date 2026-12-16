//! `ob stats export`: the performance history as JSON lines for analysis. The output is byte for byte what `tests/golden/export` holds.
//!
//! Line types, told apart by their top-level key: the manifest (`overbridge_export_version`), an OTLP/JSON `resourceSpans` request per
//! workspace session, a CTRF report per check run, and the `review`, `stage`, `denial`, `error`, `reviewer`, `usage`, `machine` and `limit`
//! lines. The format is documented in `docs/stats-export.md`. Pure: the caller reads the history and hands it over.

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
    #[expect(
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
    #[expect(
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
#[expect(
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
