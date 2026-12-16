//! Time per lifecycle stage (`src/stage-stats.ts`).
//!
//! The `stage` records split a workspace's history into spans; each turn, check run and subagent counts against the span it
//! started in. The turn and subagent rows come from `fold`, the part of `foldHistory` these views read.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::num::num;
use crate::prices::{Prices, usage_cost};
use crate::record::{Check, Claude, Record, Usage};

/// Before the first `stage` record, the stage is not known.
pub const UNKNOWN_STAGE: &str = "unknown";

/// Stages in lifecycle order, unknown first: the order the perf tab lists them in.
pub const STAGE_ORDER: [&str; 17] = [
    UNKNOWN_STAGE,
    "plan",
    "implement",
    "check",
    "check-fix",
    "mob-review",
    "review-fix",
    "pr",
    "ci",
    "ci-fix",
    "ai-review",
    "ai-fix",
    "human-review",
    "human-fix",
    "sync-main",
    "mergeable",
    "merged",
];

/// The stage that ends the work: its span takes no time.
const MERGED: &str = "merged";

/// A gap between turns longer than this counts as away, not waiting.
const AWAY_AFTER_MS: f64 = 30.0 * 60_000.0;

/// Notification types that ask the user for something.
pub(crate) const BLOCKING_NOTICES: [&str; 2] = ["permission_prompt", "elicitation_dialog"];

/// The tools that put a question or a plan to the user and wait.
pub(crate) const QUESTION_TOOLS: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

macro_rules! stats {
    ($($field:ident => $key:literal),* $(,)?) => {
        /// What one span, or every span of one stage, cost (`StageStats`); every field is a JSON number.
        #[derive(Debug, Clone, Copy, Default)]
        pub(crate) struct Stats {
            $(pub $field: f64,)*
        }

        impl Stats {
            fn add(&mut self, other: &Self) {
                $(self.$field += other.$field;)*
            }

            fn write(&self, map: &mut Map<String, Value>) {
                $(map.insert($key.to_owned(), num(self.$field));)*
            }
        }
    };
}

stats! {
    wall_ms => "wallMs",
    turns => "turns",
    turn_ms => "turnMs",
    model_ms => "modelMs",
    tool_ms => "toolMs",
    permission_ms => "permissionMs",
    question_ms => "questionMs",
    idle_ms => "idleMs",
    away_ms => "awayMs",
    tool_calls => "toolCalls",
    input_tokens => "inputTokens",
    output_tokens => "outputTokens",
    cache_read_tokens => "cacheReadTokens",
    cache_create_tokens => "cacheCreateTokens",
    cost_usd => "costUsd",
    priced_turns => "pricedTurns",
    unpriced_turns => "unpricedTurns",
    checks => "checks",
    check_failures => "checkFailures",
    check_queue_ms => "checkQueueMs",
    check_run_ms => "checkRunMs",
    subagents => "subagents",
    subagent_tokens => "subagentTokens",
    subagent_cost_usd => "subagentCostUsd",
    priced_subagents => "pricedSubagents",
    external_wait_ms => "externalWaitMs",
}

/// One stage's tally (`StageTally`).
#[derive(Debug, Clone)]
pub struct StageTally {
    stage: String,
    entries: f64,
    reentries: f64,
    stats: Stats,
}

impl StageTally {
    fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("stage".to_owned(), Value::String(self.stage.clone()));
        map.insert("entries".to_owned(), num(self.entries));
        map.insert("reentries".to_owned(), num(self.reentries));
        self.stats.write(&mut map);
        Value::Object(map)
    }
}

/// A count as the float the JSON numbers are built from.
fn count(n: usize) -> f64 {
    u32::try_from(n).map_or_else(|_| f64::from(u32::MAX), f64::from)
}

/// The gap before a turn.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Gap {
    /// `idle`, else `away`.
    pub idle: bool,
    pub start: f64,
    pub end: f64,
}

/// One finished turn (`TurnRow`), with what the views read.
#[derive(Debug)]
pub(crate) struct Turn<'a> {
    pub start: f64,
    pub end: f64,
    pub duration_ms: f64,
    pub tool_ms: f64,
    pub permission_ms: f64,
    pub question_ms: f64,
    pub working_ms: f64,
    pub calls: usize,
    pub before: Option<Gap>,
    pub usage: Option<&'a Usage>,
    pub cost_usd: Option<f64>,
}

/// One subagent run (`SubagentRow`).
#[derive(Debug)]
#[expect(
    clippy::partial_pub_fields,
    reason = "`agent` is only read through this module"
)]
pub(crate) struct Sub<'a> {
    agent: &'a str,
    pub start: Option<f64>,
    pub end: f64,
    pub usage: Option<&'a Usage>,
    pub cost_usd: Option<f64>,
}

/// A turn's tool calls so far.
#[derive(Debug, Default)]
struct Cur {
    calls: usize,
    spans: Vec<(f64, f64)>,
    permission_ms: f64,
    question_ms: f64,
}

/// Total length covered by `spans`, counting overlapping time once.
fn union_ms(spans: &mut [(f64, f64)]) -> f64 {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut total = 0.0;
    let mut end = f64::NEG_INFINITY;
    for &(from, to) in spans.iter() {
        if to <= end {
            continue;
        }
        total += to - from.max(end);
        end = to;
    }
    total
}

struct Folder<'a> {
    prices: Option<&'a Prices>,
    turns: Vec<Turn<'a>>,
    subs: Vec<Sub<'a>>,
    started: HashMap<&'a str, f64>,
    open: HashMap<&'a str, (f64, &'a str)>,
    turn_start: Option<f64>,
    last_stop: Option<f64>,
    notified_at: Option<f64>,
    before: Option<Gap>,
    cur: Cur,
}

impl<'a> Folder<'a> {
    fn reset(&mut self) {
        self.turn_start = None;
        self.last_stop = None;
        self.notified_at = None;
        self.before = None;
        self.open.clear();
    }

    fn sub_row(&mut self, agent: &'a str, at: f64) -> Option<&mut Sub<'a>> {
        if self.subs.iter().all(|s| s.agent != agent) {
            self.subs.push(Sub {
                agent,
                start: None,
                end: at,
                usage: None,
                cost_usd: None,
            });
        }
        self.subs.iter_mut().find(|s| s.agent == agent)
    }

    fn claude(&mut self, c: &'a Claude) {
        match c.event.as_str() {
            "SubagentStart" => {
                if let Some(agent) = c.agent.as_deref().filter(|a| !a.is_empty()) {
                    self.started.insert(agent, c.at);
                }
            }
            "SubagentStop" => {
                if let Some(agent) = c.agent.as_deref().filter(|a| !a.is_empty()) {
                    let begun = self.started.remove(agent);
                    if let (Some(row), Some(at)) = (self.sub_row(agent, c.at), begun) {
                        row.start = Some(at);
                    }
                }
            }
            "SessionStart" | "SessionEnd" => self.reset(),
            "UserPromptSubmit" => self.prompt(c.at),
            "PreToolUse" => {
                if let Some(id) = c.id.as_deref().filter(|i| !i.is_empty())
                    && self.turn_start.is_some()
                {
                    self.open
                        .insert(id, (c.at, c.tool.as_deref().unwrap_or("?")));
                }
            }
            "Notification" => {
                let blocking = c
                    .ntype
                    .as_deref()
                    .is_none_or(|t| BLOCKING_NOTICES.contains(&t));
                if self.turn_start.is_some() && self.notified_at.is_none() && blocking {
                    self.notified_at = Some(c.at);
                }
            }
            "PostToolUse" | "PostToolUseFailure" => self.post(c),
            "Stop" => self.stop(c.at),
            _ => {}
        }
    }

    fn prompt(&mut self, at: f64) {
        self.before = self.last_stop.map(|stop| Gap {
            idle: at - stop <= AWAY_AFTER_MS,
            start: stop,
            end: at,
        });
        self.turn_start = Some(at);
        self.last_stop = None;
        self.notified_at = None;
        self.cur = Cur::default();
        self.open.clear();
    }

    fn post(&mut self, c: &Claude) {
        let Some(id) = c.id.as_deref().filter(|i| !i.is_empty()) else {
            return;
        };
        let Some((began, tool)) = self.open.remove(id) else {
            return;
        };
        self.cur.calls += 1;
        if QUESTION_TOOLS.contains(&tool) {
            self.cur.question_ms += (c.at - began).max(0.0);
            self.notified_at = None;
            return;
        }
        let raised = self.notified_at.filter(|n| *n >= began);
        let wait = raised.map_or(0.0, |n| c.at - n);
        self.cur.permission_ms += wait;
        self.notified_at = None;
        let ms = (c.at - began - wait).max(0.0);
        self.cur.spans.push((began, began + ms));
    }

    fn stop(&mut self, at: f64) {
        if let Some(start) = self.turn_start {
            let duration_ms = at - start;
            let tool_ms = union_ms(&mut self.cur.spans);
            let cur = std::mem::take(&mut self.cur);
            self.last_stop = Some(at);
            self.turns.push(Turn {
                start,
                end: at,
                duration_ms,
                tool_ms,
                permission_ms: cur.permission_ms,
                question_ms: cur.question_ms,
                working_ms: (duration_ms - tool_ms - cur.permission_ms - cur.question_ms).max(0.0),
                calls: cur.calls,
                before: self.before,
                usage: None,
                cost_usd: None,
            });
        }
        self.turn_start = None;
        self.notified_at = None;
        self.before = None;
        self.open.clear();
    }

    fn usage(&mut self, at: f64, usage: &'a Usage) {
        if usage.tokens.calls <= 0.0 {
            return;
        }
        let cost = usage_cost(usage, self.prices);
        if let Some(last) = self.turns.last_mut()
            && last.usage.is_none()
            && at >= last.end
        {
            last.usage = Some(usage);
            if cost.is_some() {
                last.cost_usd = cost;
            }
        }
    }
}

/// The turns and subagent runs of `records` (`foldHistory`); the records need not be sorted.
pub(crate) fn fold<'a>(
    records: &[&'a Record],
    prices: Option<&'a Prices>,
) -> (Vec<Turn<'a>>, Vec<Sub<'a>>) {
    let mut sorted = records.to_vec();
    sorted.sort_by(|a, b| a.at().total_cmp(&b.at()));
    let mut f = Folder {
        prices,
        turns: Vec::new(),
        subs: Vec::new(),
        started: HashMap::new(),
        open: HashMap::new(),
        turn_start: None,
        last_stop: None,
        notified_at: None,
        before: None,
        cur: Cur::default(),
    };
    for r in sorted {
        match r {
            Record::Claude(c) => f.claude(c),
            Record::Usage(u) => f.usage(u.at, &u.usage),
            Record::Subagent(s) => {
                let cost = usage_cost(&s.usage, prices);
                if let Some(row) = f.sub_row(&s.agent, s.at) {
                    row.usage = Some(&s.usage);
                    if cost.is_some() {
                        row.cost_usd = cost;
                    }
                }
            }
            _ => {}
        }
    }
    (f.turns, f.subs)
}

/// One stretch of time in one stage.
#[derive(Debug, Clone)]
struct Span<'a> {
    stage: &'a str,
    start: f64,
    end: f64,
    entry: usize,
    from: Option<&'a str>,
    cell: Option<&'a str>,
}

/// The spans of `sorted` (by time), oldest first, the last one open until `now` unless the work merged.
/// A record that repeats the current stage starts nothing.
fn stage_spans<'a>(sorted: &[&'a Record], now: f64) -> Vec<Span<'a>> {
    let mut marks: Vec<(&str, f64, Option<&str>, Option<&str>)> = Vec::new();
    let mut previous: Option<&str> = None;
    let mut first_at: Option<f64> = None;
    for r in sorted {
        let start = match r {
            Record::Check(c) => c.at - c.run_ms,
            other => other.at(),
        };
        first_at = Some(first_at.map_or(start, |m| m.min(start)));
        if let Record::Stage(s) = r {
            if previous != Some(s.stage.as_str()) {
                marks.push((s.stage.as_str(), s.at, s.from.as_deref(), s.cell.as_deref()));
            }
            previous = Some(s.stage.as_str());
        }
    }
    let mut spans = Vec::with_capacity(marks.len() + 1);
    if let Some(first) = first_at
        && marks.first().is_none_or(|m| first < m.1)
    {
        spans.push(Span {
            stage: UNKNOWN_STAGE,
            start: first,
            end: marks.first().map_or(now, |m| m.1),
            entry: 1,
            from: None,
            cell: None,
        });
    }
    let mut entries: HashMap<&str, usize> = HashMap::new();
    for (i, &(stage, at, from, cell)) in marks.iter().enumerate() {
        let entry = entries.entry(stage).or_insert(0);
        *entry += 1;
        let end = if stage == MERGED {
            at
        } else {
            marks.get(i + 1).map_or_else(|| now.max(at), |m| m.1)
        };
        spans.push(Span {
            stage,
            start: at,
            end,
            entry: *entry,
            from,
            cell,
        });
    }
    spans
}

/// How much of the span the turns cover, each moment counted once.
fn overlap_ms(start: f64, end: f64, turns: &[Turn<'_>]) -> f64 {
    let mut cut: Vec<(f64, f64)> = turns
        .iter()
        .filter_map(|t| {
            let s = t.start.max(start);
            let e = t.end.min(end);
            (e > s).then_some((s, e))
        })
        .collect();
    cut.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut total = 0.0;
    let mut reach = start;
    for (s, e) in cut {
        total += (e - s.max(reach)).max(0.0);
        reach = reach.max(e);
    }
    total
}

fn turn_stats(t: &Turn<'_>) -> Stats {
    let gap = t.before.map_or(0.0, |b| b.end - b.start);
    let idle = t.before.is_some_and(|b| b.idle);
    let away = t.before.is_some_and(|b| !b.idle);
    let u = t.usage;
    Stats {
        turns: 1.0,
        turn_ms: t.duration_ms,
        model_ms: t.working_ms,
        tool_ms: t.tool_ms,
        permission_ms: t.permission_ms,
        question_ms: t.question_ms,
        idle_ms: if idle { gap } else { 0.0 },
        away_ms: if away { gap } else { 0.0 },
        tool_calls: count(t.calls),
        input_tokens: u.map_or(0.0, |u| {
            u.tokens.input + u.tokens.cache_create + u.tokens.cache_read
        }),
        output_tokens: u.map_or(0.0, |u| u.tokens.output),
        cache_read_tokens: u.map_or(0.0, |u| u.tokens.cache_read),
        cache_create_tokens: u.map_or(0.0, |u| u.tokens.cache_create),
        cost_usd: t.cost_usd.unwrap_or(0.0),
        priced_turns: if t.cost_usd.is_some() { 1.0 } else { 0.0 },
        unpriced_turns: if u.is_some() && t.cost_usd.is_none() {
            1.0
        } else {
            0.0
        },
        ..Stats::default()
    }
}

fn check_stats(c: &Check) -> Stats {
    Stats {
        checks: 1.0,
        check_failures: if c.exit != 0.0 && c.killed != Some(true) {
            1.0
        } else {
            0.0
        },
        check_queue_ms: c.queued_ms,
        check_run_ms: c.run_ms,
        ..Stats::default()
    }
}

fn sub_stats(s: &Sub<'_>) -> Stats {
    Stats {
        subagents: 1.0,
        subagent_tokens: s.usage.map_or(0.0, |u| {
            u.tokens.input + u.tokens.cache_create + u.tokens.cache_read + u.tokens.output
        }),
        subagent_cost_usd: s.cost_usd.unwrap_or(0.0),
        priced_subagents: if s.cost_usd.is_some() { 1.0 } else { 0.0 },
        ..Stats::default()
    }
}

/// One span's cost; `entered` is false for a span that began before the window and was cut to it.
pub(crate) struct SpanStats<'a> {
    pub stage: &'a str,
    pub entry: usize,
    pub stats: Stats,
    pub entered: bool,
    pub start: f64,
    pub end: f64,
    pub from: Option<&'a str>,
    pub cell: Option<&'a str>,
}

/// Each span (cut to the window from `since`) with what it cost.
fn span_stats<'a>(
    sorted: &[&'a Record],
    now: f64,
    since: f64,
    prices: Option<&'a Prices>,
) -> Vec<SpanStats<'a>> {
    let (turns, subs) = fold(sorted, prices);
    let checks: Vec<&Check> = sorted
        .iter()
        .filter_map(|r| match r {
            Record::Check(c) => Some(c),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    for whole in stage_spans(sorted, now) {
        if whole.end <= since {
            continue;
        }
        let start = whole.start.max(since);
        let end = whole.end;
        let within = |at: f64| at >= start && at < end;
        let mut sum = Stats::default();
        for t in turns.iter().filter(|t| within(t.start)) {
            sum.add(&turn_stats(t));
        }
        for c in checks.iter().filter(|c| within(c.at - c.run_ms)) {
            sum.add(&check_stats(c));
        }
        for s in subs.iter().filter(|s| within(s.start.unwrap_or(s.end))) {
            sum.add(&sub_stats(s));
        }
        let wall = end - start;
        sum.wall_ms = wall;
        sum.external_wait_ms = (wall - overlap_ms(start, end, &turns)).max(0.0);
        out.push(SpanStats {
            stage: whole.stage,
            entry: whole.entry,
            stats: sum,
            entered: whole.start >= since,
            start,
            end,
            from: whole.from,
            cell: whole.cell,
        });
    }
    out
}

/// `spanStats(records, now, since, prices)` for the export: each span cut to the window, with its cost; the records need not be sorted.
pub(crate) fn export_spans<'a>(
    records: &[&'a Record],
    now: f64,
    since: f64,
    prices: Option<&'a Prices>,
) -> Vec<SpanStats<'a>> {
    let mut sorted = records.to_vec();
    sorted.sort_by(|a, b| a.at().total_cmp(&b.at()));
    span_stats(&sorted, now, since, prices)
}

/// `workspaceStages(records, now, since, prices)`: the stage tallies of one workspace; `records` is its whole history.
#[must_use]
pub fn per_workspace(
    records: &[Record],
    now: f64,
    since: f64,
    prices: Option<&Prices>,
) -> Vec<StageTally> {
    let mut sorted: Vec<&Record> = records.iter().collect();
    sorted.sort_by(|a, b| a.at().total_cmp(&b.at()));
    let per_span = span_stats(&sorted, now, since, prices);
    let mut order: Vec<&str> = Vec::new();
    for s in &per_span {
        if !order.contains(&s.stage) {
            order.push(s.stage);
        }
    }
    order
        .into_iter()
        .map(|stage| {
            let mut tally = StageTally {
                stage: stage.to_owned(),
                entries: 0.0,
                reentries: 0.0,
                stats: Stats::default(),
            };
            let mut entries = 0;
            let mut reentries = 0;
            for s in per_span.iter().filter(|s| s.stage == stage) {
                if s.entered {
                    entries += 1;
                    if s.entry > 1 {
                        reentries += 1;
                    }
                }
                tally.stats.add(&s.stats);
            }
            tally.entries = count(entries);
            tally.reentries = count(reentries);
            tally
        })
        .collect()
}

/// `mergeTallies(lists, STAGE_ORDER)`.
#[must_use]
pub fn merged(lists: &[Vec<StageTally>]) -> Vec<StageTally> {
    let mut out: Vec<StageTally> = Vec::new();
    for t in lists.iter().flatten() {
        if out.iter().all(|o| o.stage != t.stage) {
            out.push(StageTally {
                stage: t.stage.clone(),
                entries: 0.0,
                reentries: 0.0,
                stats: Stats::default(),
            });
        }
        if let Some(o) = out.iter_mut().find(|o| o.stage == t.stage) {
            o.entries += t.entries;
            o.reentries += t.reentries;
            o.stats.add(&t.stats);
        }
    }
    out.sort_by_key(|t| {
        STAGE_ORDER
            .iter()
            .position(|s| *s == t.stage)
            .unwrap_or(STAGE_ORDER.len())
    });
    out
}

/// The tallies as the JSON array `JSON.stringify` writes.
#[must_use]
pub fn to_json(tallies: &[StageTally]) -> Value {
    Value::Array(tallies.iter().map(StageTally::to_json).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn records(lines: &[&str]) -> Vec<Record> {
        lines
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn json(t: &[StageTally]) -> String {
        serde_json::to_string(&to_json(t)).unwrap()
    }

    #[test]
    fn a_repeated_stage_starts_nothing_and_merged_takes_no_time() {
        let r = records(&[
            r#"{"kind":"stage","at":100,"stage":"plan"}"#,
            r#"{"kind":"stage","at":200,"stage":"plan"}"#,
            r#"{"kind":"stage","at":300,"stage":"merged"}"#,
        ]);
        let t = per_workspace(&r, 1000.0, 0.0, None);
        let walls: Vec<(String, f64)> = t
            .iter()
            .map(|t| (t.stage.clone(), t.stats.wall_ms))
            .collect();
        assert_eq!(
            walls,
            [("plan".to_owned(), 200.0), ("merged".to_owned(), 0.0)]
        );
    }

    #[test]
    fn a_span_cut_by_the_window_is_not_an_entry() {
        let r = records(&[
            r#"{"kind":"stage","at":100,"stage":"plan"}"#,
            r#"{"kind":"stage","at":500,"stage":"ci"}"#,
            r#"{"kind":"stage","at":700,"stage":"plan"}"#,
        ]);
        let t = per_workspace(&r, 1000.0, 300.0, None);
        let rows: Vec<(String, f64, f64, f64)> = t
            .iter()
            .map(|t| (t.stage.clone(), t.entries, t.reentries, t.stats.wall_ms))
            .collect();
        assert_eq!(
            rows,
            [
                ("plan".to_owned(), 1.0, 1.0, 500.0),
                ("ci".to_owned(), 1.0, 0.0, 200.0)
            ]
        );
    }

    #[test]
    fn a_prompt_after_thirty_minutes_is_away_and_a_turn_counts_in_its_span() {
        let r = records(&[
            r#"{"kind":"claude","at":0,"event":"UserPromptSubmit"}"#,
            r#"{"kind":"claude","at":10,"event":"Stop"}"#,
            r#"{"kind":"claude","at":1800011,"event":"UserPromptSubmit"}"#,
            r#"{"kind":"claude","at":1800021,"event":"Stop"}"#,
        ]);
        let t = per_workspace(&r, 1_900_000.0, 0.0, None);
        let want = r#"[{"stage":"unknown","entries":1,"reentries":0,"wallMs":1900000,"turns":2,"turnMs":20,"modelMs":20,"toolMs":0,"permissionMs":0,"questionMs":0,"idleMs":0,"awayMs":1800001,"toolCalls":0,"inputTokens":0,"outputTokens":0,"cacheReadTokens":0,"cacheCreateTokens":0,"costUsd":0,"pricedTurns":0,"unpricedTurns":0,"checks":0,"checkFailures":0,"checkQueueMs":0,"checkRunMs":0,"subagents":0,"subagentTokens":0,"subagentCostUsd":0,"pricedSubagents":0,"externalWaitMs":1899980}]"#;
        assert_eq!(json(&t), want);
    }

    #[test]
    fn a_question_tool_is_blocked_time_and_a_permission_prompt_comes_off_tool_time() {
        let r = records(&[
            r#"{"kind":"claude","at":0,"event":"UserPromptSubmit"}"#,
            r#"{"kind":"claude","at":1,"event":"PreToolUse","id":"a","tool":"AskUserQuestion"}"#,
            r#"{"kind":"claude","at":51,"event":"PostToolUse","id":"a"}"#,
            r#"{"kind":"claude","at":52,"event":"PreToolUse","id":"b","tool":"Bash"}"#,
            r#"{"kind":"claude","at":60,"event":"Notification","ntype":"permission_prompt"}"#,
            r#"{"kind":"claude","at":80,"event":"PostToolUse","id":"b"}"#,
            r#"{"kind":"claude","at":100,"event":"Stop"}"#,
        ]);
        let refs: Vec<&Record> = r.iter().collect();
        let (turns, _) = fold(&refs, None);
        let t = &turns[0];
        assert_eq!(
            (
                t.question_ms,
                t.permission_ms,
                t.tool_ms,
                t.working_ms,
                t.calls
            ),
            (50.0, 20.0, 8.0, 22.0, 2)
        );
    }

    #[test]
    fn subagent_time_counts_where_it_started_else_where_it_ended() {
        let r = records(&[
            r#"{"kind":"claude","at":10,"event":"SubagentStart","agent":"x"}"#,
            r#"{"kind":"claude","at":20,"event":"SubagentStop","agent":"x"}"#,
            r#"{"kind":"claude","at":30,"event":"SubagentStop","agent":"y"}"#,
            r#"{"kind":"stage","at":15,"stage":"plan"}"#,
        ]);
        let refs: Vec<&Record> = r.iter().collect();
        let (_, subs) = fold(&refs, None);
        let starts: Vec<(Option<f64>, f64)> = subs.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(starts, [(Some(10.0), 20.0), (None, 30.0)]);
        let t = per_workspace(&r, 100.0, 0.0, None);
        let counts: Vec<(String, f64)> = t
            .iter()
            .map(|t| (t.stage.clone(), t.stats.subagents))
            .collect();
        assert_eq!(
            counts,
            [("unknown".to_owned(), 1.0), ("plan".to_owned(), 1.0)]
        );
    }

    #[test]
    fn merging_orders_by_lifecycle_and_unknown_stages_go_last() {
        let a = records(&[
            r#"{"kind":"stage","at":0,"stage":"zzz"}"#,
            r#"{"kind":"stage","at":10,"stage":"ci"}"#,
            r#"{"kind":"stage","at":20,"stage":"plan"}"#,
        ]);
        let t = per_workspace(&a, 30.0, 0.0, None);
        let order: Vec<String> = merged(&[t.clone(), t])
            .iter()
            .map(|t| format!("{}:{}", t.stage, t.entries))
            .collect();
        assert_eq!(order, ["plan:2", "ci:2", "zzz:2"]);
    }
}
