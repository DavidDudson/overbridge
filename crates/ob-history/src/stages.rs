//! Time per lifecycle stage.
//!
//! The `stage` records split a workspace's history into spans; each turn, check run and subagent counts
//! against the span it started in.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::num::num;
use crate::prices::{Prices, usage_cost};
use crate::record::{Check, Claude, Record, Stage, Subagent, Usage, measured_agents};
use crate::summary::check_failed;

/// Before the first `stage` record, the stage is not known.
pub(crate) const UNKNOWN_STAGE: &str = "unknown";

/// Stages in lifecycle order, unknown first: the order the perf tab lists them in.
pub(crate) const STAGE_ORDER: [&str; 17] = [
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
pub(crate) const MERGED: &str = "merged";

/// A gap between turns longer than this counts as away, not waiting.
const AWAY_AFTER_MS: f64 = 30.0 * 60_000.0;

/// Notification types that ask the user for something.
pub(crate) const BLOCKING_NOTICES: [&str; 2] = ["permission_prompt", "elicitation_dialog"];

/// The tools that put a question or a plan to the user and wait.
pub(crate) const QUESTION_TOOLS: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

macro_rules! stats {
    ($($field:ident => $key:literal),* $(,)?) => {
        /// What one span, or every span of one stage, cost; every field is a JSON number.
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
    subagent_cache_tokens => "subagentCacheTokens",
    subagent_cost_usd => "subagentCostUsd",
    priced_subagents => "pricedSubagents",
    external_wait_ms => "externalWaitMs",
}

/// One stage's tally.
#[derive(Debug, Clone)]
pub(crate) struct StageTally {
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
fn count(size: usize) -> f64 {
    u32::try_from(size).map_or_else(|_| f64::from(u32::MAX), f64::from)
}

/// The gap before a turn.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Gap {
    /// `idle`, else `away`.
    pub idle: bool,
    pub start: f64,
    pub end: f64,
}

/// One finished turn, with what the views read.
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

/// One subagent run.
#[derive(Debug)]
pub(crate) struct Sub<'a> {
    pub agent: &'a str,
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
    spans.sort_by(|left, second| left.0.total_cmp(&second.0));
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
    measured: HashSet<&'a str>,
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
        if self.subs.iter().all(|text| text.agent != agent) {
            self.subs.push(Sub {
                agent,
                start: None,
                end: at,
                usage: None,
                cost_usd: None,
            });
        }
        self.subs.iter_mut().find(|text| text.agent == agent)
    }

    fn claude(&mut self, ch: &'a Claude) {
        match ch.event.as_str() {
            "SubagentStart" => self.subagent_start(ch),
            "SubagentStop" => self.subagent_stop(ch),
            "SessionStart" | "SessionEnd" => self.reset(),
            "UserPromptSubmit" => self.prompt(ch.at),
            "PreToolUse" => self.pre_tool(ch),
            "Notification" => self.notification(ch),
            "PostToolUse" | "PostToolUseFailure" => self.post(ch),
            "Stop" => self.stop(ch.at),
            _ => {}
        }
    }

    fn subagent_start(&mut self, ch: &'a Claude) {
        let Some(agent) = ch.agent.as_deref().filter(|left| !left.is_empty()) else {
            return;
        };
        self.started.insert(agent, ch.at);
    }

    fn subagent_stop(&mut self, ch: &'a Claude) {
        let Some(agent) = ch.agent.as_deref().filter(|left| !left.is_empty()) else {
            return;
        };
        let begun = self.started.remove(agent);
        if ch.is_phantom_stop(begun.is_some(), &self.measured) {
            return;
        }
        if let (Some(row), Some(at)) = (self.sub_row(agent, ch.at), begun) {
            row.start = Some(at);
        }
    }

    fn pre_tool(&mut self, ch: &'a Claude) {
        let Some(id) = ch.id.as_deref().filter(|idx| !idx.is_empty()) else {
            return;
        };
        if self.turn_start.is_some() {
            self.open
                .insert(id, (ch.at, ch.tool.as_deref().unwrap_or("?")));
        }
    }

    fn notification(&mut self, ch: &Claude) {
        let blocking = ch
            .ntype
            .as_deref()
            .is_none_or(|item| BLOCKING_NOTICES.contains(&item));
        if self.turn_start.is_some() && self.notified_at.is_none() && blocking {
            self.notified_at = Some(ch.at);
        }
    }

    fn subagent(&mut self, text: &'a Subagent) {
        let cost = usage_cost(&text.usage, self.prices);
        let Some(row) = self.sub_row(&text.agent, text.at) else {
            return;
        };
        row.usage = Some(&text.usage);
        if cost.is_some() {
            row.cost_usd = cost;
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

    fn post(&mut self, ch: &Claude) {
        let Some(id) = ch.id.as_deref().filter(|idx| !idx.is_empty()) else {
            return;
        };
        let Some((began, tool)) = self.open.remove(id) else {
            return;
        };
        self.cur.calls = self.cur.calls.saturating_add(1);
        if QUESTION_TOOLS.contains(&tool) {
            self.cur.question_ms += (ch.at - began).max(0.0);
            self.notified_at = None;
            return;
        }
        let raised = self.notified_at.filter(|size| *size >= began);
        let wait = raised.map_or(0.0, |size| ch.at - size);
        self.cur.permission_ms += wait;
        self.notified_at = None;
        let ms = (ch.at - began - wait).max(0.0);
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

/// The turns and subagent runs of `records`; the records need not be sorted.
pub(crate) fn fold<'a>(
    records: &[&'a Record],
    prices: Option<&'a Prices>,
) -> (Vec<Turn<'a>>, Vec<Sub<'a>>) {
    let mut sorted = records.to_vec();
    sorted.sort_by(|left, second| left.at().total_cmp(&second.at()));
    let mut file = Folder {
        prices,
        turns: Vec::new(),
        subs: Vec::new(),
        started: HashMap::new(),
        measured: measured_agents(records),
        open: HashMap::new(),
        turn_start: None,
        last_stop: None,
        notified_at: None,
        before: None,
        cur: Cur::default(),
    };
    for rec in sorted {
        if let Record::Claude(ch) = rec {
            file.claude(ch);
        } else if let Record::Usage(user) = rec {
            file.usage(user.at, &user.usage);
        } else if let Record::Subagent(text) = rec {
            file.subagent(text);
        }
    }
    (file.turns, file.subs)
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

/// What bounds a workspace's spans.
struct Marks<'a> {
    /// The stage records that start a span.
    stages: Vec<&'a Stage>,
    /// When the history starts.
    first_at: Option<f64>,
    /// When the workspace was removed, oldest first.
    removed: Vec<f64>,
}

/// The marks of `sorted`, which is by time. A record that repeats the current stage starts nothing, unless
/// the workspace was removed in between.
fn marks_of<'a>(sorted: &[&'a Record]) -> Marks<'a> {
    let mut stages: Vec<&Stage> = Vec::new();
    let mut first_at: Option<f64> = None;
    let mut removed = Vec::new();
    let mut current: Option<&str> = None;
    for rec in sorted {
        let start = if let Record::Check(ch) = rec {
            ch.at - ch.run_ms
        } else {
            rec.at()
        };
        first_at = Some(first_at.map_or(start, |meta| meta.min(start)));
        if let Record::Removed(gone) = rec {
            removed.push(gone.at);
            current = None;
        } else if let Record::Stage(text) = rec
            && current != Some(text.stage.as_str())
        {
            current = Some(text.stage.as_str());
            stages.push(text);
        }
    }
    Marks {
        stages,
        first_at,
        removed,
    }
}

/// Where an open span ends: now for a listed workspace, else its last record, since nothing runs there.
fn horizon(last_at: Option<f64>, now: f64, listed: bool) -> f64 {
    if listed {
        now
    } else {
        last_at.map_or(now, |at| at.min(now))
    }
}

/// `end`, cut at the first removal from `start` on.
fn until_removed(removed: &[f64], start: f64, end: f64) -> f64 {
    removed
        .iter()
        .find(|at| **at >= start)
        .map_or(end, |at| at.min(end))
}

/// The spans of `marks`, oldest first, the last one open until `now` unless the work merged.
fn stage_spans<'a>(history: &Marks<'a>, now: f64) -> Vec<Span<'a>> {
    let (marks, first_at) = (&history.stages, history.first_at);
    let mut spans = Vec::with_capacity(marks.len().saturating_add(1));
    if let Some(first) = first_at
        && marks.first().is_none_or(|meta| first < meta.at)
    {
        spans.push(Span {
            stage: UNKNOWN_STAGE,
            start: first,
            end: until_removed(
                &history.removed,
                first,
                marks.first().map_or(now, |meta| meta.at),
            ),
            entry: 1,
            from: None,
            cell: None,
        });
    }
    let mut entries: HashMap<&str, usize> = HashMap::new();
    let mut previous = f64::NEG_INFINITY;
    for (idx, mark) in marks.iter().enumerate() {
        let (stage, at) = (mark.stage.as_str(), mark.at);
        // a removal in between starts another workspace, which has entered no stage yet
        if history
            .removed
            .iter()
            .any(|gone| (previous..=at).contains(gone))
        {
            entries.clear();
        }
        previous = at;
        let entry = entries.entry(stage).or_insert(0);
        *entry = entry.saturating_add(1);
        let end = if stage == MERGED {
            at
        } else {
            marks
                .get(idx.saturating_add(1))
                .map_or_else(|| now.max(at), |meta| meta.at)
        };
        spans.push(Span {
            stage,
            start: at,
            end: until_removed(&history.removed, at, end),
            entry: *entry,
            from: mark.from.as_deref(),
            cell: mark.cell.as_deref(),
        });
    }
    spans
}

/// How much of the span the turns cover, each moment counted once.
fn overlap_ms(start: f64, end: f64, turns: &[TurnFact]) -> f64 {
    let mut cut: Vec<(f64, f64)> = turns
        .iter()
        .filter_map(|turn| {
            let text = turn.start.max(start);
            let err = turn.end.min(end);
            (err > text).then_some((text, err))
        })
        .collect();
    cut.sort_by(|left, second| left.0.total_cmp(&second.0));
    let mut total = 0.0;
    let mut reach = start;
    for (text, err) in cut {
        total += (err - text.max(reach)).max(0.0);
        reach = reach.max(err);
    }
    total
}

/// What one turn adds to a span, without the zeroes of `Stats`.
#[derive(Debug, Clone, Copy)]
struct TurnFact {
    start: f64,
    end: f64,
    turn_ms: f64,
    model_ms: f64,
    tool_ms: f64,
    permission_ms: f64,
    question_ms: f64,
    gap_ms: f64,
    /// Whether the gap before was idle rather than away, none without a gap.
    gap_idle: Option<bool>,
    tool_calls: f64,
    input_tokens: f64,
    output_tokens: f64,
    cache_read_tokens: f64,
    cache_create_tokens: f64,
    cost_usd: f64,
    /// Whether a turn with a usage record or a cost has a price.
    priced: Option<bool>,
}

impl TurnFact {
    fn of(item: &Turn<'_>) -> Self {
        let user = item.usage;
        Self {
            start: item.start,
            end: item.end,
            turn_ms: item.duration_ms,
            model_ms: item.working_ms,
            tool_ms: item.tool_ms,
            permission_ms: item.permission_ms,
            question_ms: item.question_ms,
            gap_ms: item.before.map_or(0.0, |second| second.end - second.start),
            gap_idle: item.before.map(|second| second.idle),
            tool_calls: count(item.calls),
            input_tokens: user.map_or(0.0, |user| {
                user.tokens.input + user.tokens.cache_create + user.tokens.cache_read
            }),
            output_tokens: user.map_or(0.0, |user| user.tokens.output),
            cache_read_tokens: user.map_or(0.0, |user| user.tokens.cache_read),
            cache_create_tokens: user.map_or(0.0, |user| user.tokens.cache_create),
            cost_usd: item.cost_usd.unwrap_or(0.0),
            priced: (user.is_some() || item.cost_usd.is_some()).then(|| item.cost_usd.is_some()),
        }
    }

    fn stats(&self) -> Stats {
        let idle = self.gap_idle == Some(true);
        let away = self.gap_idle == Some(false);
        Stats {
            turns: 1.0,
            turn_ms: self.turn_ms,
            model_ms: self.model_ms,
            tool_ms: self.tool_ms,
            permission_ms: self.permission_ms,
            question_ms: self.question_ms,
            idle_ms: if idle { self.gap_ms } else { 0.0 },
            away_ms: if away { self.gap_ms } else { 0.0 },
            tool_calls: self.tool_calls,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_create_tokens: self.cache_create_tokens,
            cost_usd: self.cost_usd,
            priced_turns: if self.priced == Some(true) { 1.0 } else { 0.0 },
            unpriced_turns: if self.priced == Some(false) { 1.0 } else { 0.0 },
            ..Stats::default()
        }
    }
}

/// What one check run adds to a span.
#[derive(Debug, Clone, Copy)]
struct CheckFact {
    start: f64,
    queued_ms: f64,
    run_ms: f64,
    failed: bool,
}

impl CheckFact {
    fn of(ch: &Check) -> Self {
        Self {
            start: ch.at - ch.run_ms,
            queued_ms: ch.queued_ms,
            run_ms: ch.run_ms,
            failed: check_failed(ch),
        }
    }

    fn stats(&self) -> Stats {
        Stats {
            checks: 1.0,
            check_failures: if self.failed { 1.0 } else { 0.0 },
            check_queue_ms: self.queued_ms,
            check_run_ms: self.run_ms,
            ..Stats::default()
        }
    }
}

/// What one subagent run adds to a span.
#[derive(Debug, Clone, Copy)]
struct SubFact {
    start: f64,
    tokens: f64,
    cache_tokens: f64,
    cost_usd: Option<f64>,
}

impl SubFact {
    fn of(text: &Sub<'_>) -> Self {
        Self {
            start: text.start.unwrap_or(text.end),
            tokens: text.usage.map_or(0.0, |user| {
                user.tokens.input
                    + user.tokens.cache_create
                    + user.tokens.cache_read
                    + user.tokens.output
            }),
            cache_tokens: text.usage.map_or(0.0, |user| {
                user.tokens.cache_create + user.tokens.cache_read
            }),
            cost_usd: text.cost_usd,
        }
    }

    fn stats(&self) -> Stats {
        Stats {
            subagents: 1.0,
            subagent_tokens: self.tokens,
            subagent_cache_tokens: self.cache_tokens,
            subagent_cost_usd: self.cost_usd.unwrap_or(0.0),
            priced_subagents: if self.cost_usd.is_some() { 1.0 } else { 0.0 },
            ..Stats::default()
        }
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

/// The numbers the spans of one workspace are costed from, each with the time that places it in a span.
#[derive(Debug, Default)]
struct Facts {
    turns: Vec<TurnFact>,
    checks: Vec<CheckFact>,
    subs: Vec<SubFact>,
}

fn facts(sorted: &[&Record], prices: Option<&Prices>) -> Facts {
    let (turns, subs) = fold(sorted, prices);
    let mut checks: Vec<CheckFact> = sorted
        .iter()
        .filter_map(|rec| {
            if let Record::Check(ch) = rec {
                Some(CheckFact::of(ch))
            } else {
                None
            }
        })
        .collect();
    checks.shrink_to_fit();
    Facts {
        turns: turns.iter().map(TurnFact::of).collect(),
        checks,
        subs: subs.iter().map(SubFact::of).collect(),
    }
}

/// Each span (cut to the window from `since`) with what it cost.
fn span_stats<'a>(history: &Marks<'a>, facts: &Facts, now: f64, since: f64) -> Vec<SpanStats<'a>> {
    let mut out = Vec::new();
    for whole in stage_spans(history, now) {
        if whole.end <= since {
            continue;
        }
        let start = whole.start.max(since);
        let end = whole.end;
        let within = |at: f64| at >= start && at < end;
        let mut sum = Stats::default();
        for turn in facts.turns.iter().filter(|item| within(item.start)) {
            sum.add(&turn.stats());
        }
        for check in facts.checks.iter().filter(|item| within(item.start)) {
            sum.add(&check.stats());
        }
        for sub in facts.subs.iter().filter(|item| within(item.start)) {
            sum.add(&sub.stats());
        }
        let wall = end - start;
        sum.wall_ms = wall;
        sum.external_wait_ms = (wall - overlap_ms(start, end, &facts.turns)).max(0.0);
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

/// Each span cut to the window, with its cost, for the export; the records need not be sorted.
pub(crate) fn export_spans<'a>(
    records: &[&'a Record],
    now: f64,
    since: f64,
    prices: Option<&'a Prices>,
    listed: bool,
) -> Vec<SpanStats<'a>> {
    let mut sorted = records.to_vec();
    sorted.sort_by(|left, second| left.at().total_cmp(&second.at()));
    let until = horizon(sorted.last().map(|rec| rec.at()), now, listed);
    span_stats(&marks_of(&sorted), &facts(&sorted, prices), until, since)
}

/// One workspace's whole history as the stage views need it, so a window can be tallied again without the records.
#[derive(Debug)]
pub(crate) struct Timeline {
    marks: Vec<Stage>,
    first_at: Option<f64>,
    removed: Vec<f64>,
    last_at: Option<f64>,
    facts: Facts,
}

impl Timeline {
    pub(crate) fn new(records: &[Record], prices: Option<&Prices>) -> Self {
        let mut sorted: Vec<&Record> = records.iter().collect();
        sorted.sort_by(|left, second| left.at().total_cmp(&second.at()));
        let Marks {
            stages,
            first_at,
            removed,
        } = marks_of(&sorted);
        Self {
            marks: stages.into_iter().cloned().collect(),
            first_at,
            removed,
            last_at: sorted.last().map(|rec| rec.at()),
            facts: facts(&sorted, prices),
        }
    }

    /// The stage tallies of the window from `since`.
    pub(crate) fn tallies(&self, now: f64, since: f64, listed: bool) -> Vec<StageTally> {
        let history = Marks {
            stages: self.marks.iter().collect(),
            first_at: self.first_at,
            removed: self.removed.clone(),
        };
        let until = horizon(self.last_at, now, listed);
        let per_span = span_stats(&history, &self.facts, until, since);
        let mut order: Vec<&str> = Vec::new();
        for text in &per_span {
            if !order.contains(&text.stage) {
                order.push(text.stage);
            }
        }
        order
            .into_iter()
            .map(|stage| stage_tally(stage, &per_span))
            .collect()
    }
}

/// The stage tallies of one workspace; `records` is its whole history.
#[must_use]
pub(crate) fn per_workspace(
    records: &[Record],
    now: f64,
    since: f64,
    prices: Option<&Prices>,
    listed: bool,
) -> Vec<StageTally> {
    Timeline::new(records, prices).tallies(now, since, listed)
}

fn stage_tally(stage: &str, per_span: &[SpanStats<'_>]) -> StageTally {
    let mut tally = StageTally {
        stage: stage.to_owned(),
        entries: 0.0,
        reentries: 0.0,
        stats: Stats::default(),
    };
    let mut entries = 0_usize;
    let mut reentries = 0_usize;
    for text in per_span.iter().filter(|text| text.stage == stage) {
        if text.entered {
            entries = entries.saturating_add(1);
            reentries = reentries.saturating_add(usize::from(text.entry > 1));
        }
        tally.stats.add(&text.stats);
    }
    tally.entries = count(entries);
    tally.reentries = count(reentries);
    tally
}

#[must_use]
pub(crate) fn merged(lists: &[Vec<StageTally>]) -> Vec<StageTally> {
    let mut out: Vec<StageTally> = Vec::new();
    for item in lists.iter().flatten() {
        if out.iter().all(|opts| opts.stage != item.stage) {
            out.push(StageTally {
                stage: item.stage.clone(),
                entries: 0.0,
                reentries: 0.0,
                stats: Stats::default(),
            });
        }
        if let Some(opts) = out.iter_mut().find(|opts| opts.stage == item.stage) {
            opts.entries += item.entries;
            opts.reentries += item.reentries;
            opts.stats.add(&item.stats);
        }
    }
    out.sort_by_key(|item| {
        STAGE_ORDER
            .iter()
            .position(|text| *text == item.stage)
            .unwrap_or(STAGE_ORDER.len())
    });
    out
}

/// The tallies as a JSON array.
#[must_use]
pub(crate) fn to_json(tallies: &[StageTally]) -> Value {
    Value::Array(tallies.iter().map(StageTally::to_json).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn records(lines: &[&str]) -> Vec<Record> {
        lines
            .iter()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn json(item: &[StageTally]) -> String {
        serde_json::to_string(&to_json(item)).unwrap()
    }

    #[test]
    fn a_repeated_stage_starts_nothing_and_merged_takes_no_time() {
        let rec = records(&[
            r#"{"kind":"stage","at":100,"stage":"plan"}"#,
            r#"{"kind":"stage","at":200,"stage":"plan"}"#,
            r#"{"kind":"stage","at":300,"stage":"merged"}"#,
        ]);
        let item = per_workspace(&rec, 1000.0, 0.0, None, true);
        let walls: Vec<(String, f64)> = item
            .iter()
            .map(|item| (item.stage.clone(), item.stats.wall_ms))
            .collect();
        assert_eq!(
            walls,
            [("plan".to_owned(), 200.0), ("merged".to_owned(), 0.0)]
        );
    }

    #[rstest::rstest]
    #[case::open_until_now(&[], true, vec![("plan", 100.0), ("ci", 9800.0)])]
    #[case::unlisted_ends_at_its_last_record(&[], false, vec![("plan", 100.0), ("ci", 50.0)])]
    #[case::removal_ends_the_span(
        &[r#"{"kind":"removed","at":260}"#],
        true,
        vec![("plan", 100.0), ("ci", 60.0)]
    )]
    #[case::the_same_stage_opens_again_after_removal(
        &[r#"{"kind":"removed","at":260}"#, r#"{"kind":"stage","at":9000,"stage":"ci"}"#],
        true,
        vec![("plan", 100.0), ("ci", 1060.0)]
    )]
    fn a_span_ends_when_the_workspace_is_gone(
        #[case] later: &[&str],
        #[case] listed: bool,
        #[case] want: Vec<(&str, f64)>,
    ) {
        let mut lines = vec![
            r#"{"kind":"stage","at":100,"stage":"plan"}"#,
            r#"{"kind":"stage","at":200,"stage":"ci"}"#,
            r#"{"kind":"tasks","at":250,"total":1,"done":0,"blocked":0}"#,
        ];
        lines.extend(later);

        let walls: Vec<(String, f64)> =
            per_workspace(&records(&lines), 10_000.0, 0.0, None, listed)
                .into_iter()
                .map(|item| (item.stage, item.stats.wall_ms))
                .collect();

        let got: Vec<(&str, f64)> = walls
            .iter()
            .map(|(stage, ms)| (stage.as_str(), *ms))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn a_stage_after_removal_is_not_a_re_entry() {
        let lines = [
            r#"{"kind":"stage","at":100,"stage":"ci"}"#,
            r#"{"kind":"removed","at":200}"#,
            r#"{"kind":"stage","at":300,"stage":"ci"}"#,
        ];
        let item = per_workspace(&records(&lines), 400.0, 0.0, None, true);

        assert_eq!(
            item.first().map(|ci| (ci.entries, ci.reentries)),
            Some((2.0, 0.0))
        );
    }

    #[test]
    fn a_span_cut_by_the_window_is_not_an_entry() {
        let rec = records(&[
            r#"{"kind":"stage","at":100,"stage":"plan"}"#,
            r#"{"kind":"stage","at":500,"stage":"ci"}"#,
            r#"{"kind":"stage","at":700,"stage":"plan"}"#,
        ]);
        let item = per_workspace(&rec, 1000.0, 300.0, None, true);
        let rows: Vec<(String, f64, f64, f64)> = item
            .iter()
            .map(|item| {
                (
                    item.stage.clone(),
                    item.entries,
                    item.reentries,
                    item.stats.wall_ms,
                )
            })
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
        let rec = records(&[
            r#"{"kind":"claude","at":0,"event":"UserPromptSubmit"}"#,
            r#"{"kind":"claude","at":10,"event":"Stop"}"#,
            r#"{"kind":"claude","at":1800011,"event":"UserPromptSubmit"}"#,
            r#"{"kind":"claude","at":1800021,"event":"Stop"}"#,
        ]);
        let item = per_workspace(&rec, 1_900_000.0, 0.0, None, true);
        let want = r#"[{"stage":"unknown","entries":1,"reentries":0,"wallMs":1900000,"turns":2,"turnMs":20,"modelMs":20,"toolMs":0,"permissionMs":0,"questionMs":0,"idleMs":0,"awayMs":1800001,"toolCalls":0,"inputTokens":0,"outputTokens":0,"cacheReadTokens":0,"cacheCreateTokens":0,"costUsd":0,"pricedTurns":0,"unpricedTurns":0,"checks":0,"checkFailures":0,"checkQueueMs":0,"checkRunMs":0,"subagents":0,"subagentTokens":0,"subagentCacheTokens":0,"subagentCostUsd":0,"pricedSubagents":0,"externalWaitMs":1899980}]"#;
        assert_eq!(json(&item), want);
    }

    #[test]
    fn a_question_tool_is_blocked_time_and_a_permission_prompt_comes_off_tool_time() {
        let rec = records(&[
            r#"{"kind":"claude","at":0,"event":"UserPromptSubmit"}"#,
            r#"{"kind":"claude","at":1,"event":"PreToolUse","id":"a","tool":"AskUserQuestion"}"#,
            r#"{"kind":"claude","at":51,"event":"PostToolUse","id":"a"}"#,
            r#"{"kind":"claude","at":52,"event":"PreToolUse","id":"b","tool":"Bash"}"#,
            r#"{"kind":"claude","at":60,"event":"Notification","ntype":"permission_prompt"}"#,
            r#"{"kind":"claude","at":80,"event":"PostToolUse","id":"b"}"#,
            r#"{"kind":"claude","at":100,"event":"Stop"}"#,
        ]);
        let refs: Vec<&Record> = rec.iter().collect();
        let (turns, _) = fold(&refs, None);
        let item = &turns[0];
        assert_eq!(
            (
                item.question_ms,
                item.permission_ms,
                item.tool_ms,
                item.working_ms,
                item.calls
            ),
            (50.0, 20.0, 8.0, 22.0, 2)
        );
    }

    #[test]
    fn subagent_time_counts_where_it_started_else_where_it_ended() {
        let rec = records(&[
            r#"{"kind":"claude","at":10,"event":"SubagentStart","agent":"x"}"#,
            r#"{"kind":"claude","at":20,"event":"SubagentStop","agent":"x"}"#,
            r#"{"kind":"claude","at":30,"event":"SubagentStop","agent":"y","atype":"Explore"}"#,
            r#"{"kind":"claude","at":40,"event":"SubagentStop","agent":"z"}"#,
            r#"{"kind":"stage","at":15,"stage":"plan"}"#,
        ]);
        let refs: Vec<&Record> = rec.iter().collect();
        let (_, subs) = fold(&refs, None);
        let starts: Vec<(Option<f64>, f64)> =
            subs.iter().map(|text| (text.start, text.end)).collect();
        assert_eq!(starts, [(Some(10.0), 20.0), (None, 30.0)]);
        let item = per_workspace(&rec, 100.0, 0.0, None, true);
        let counts: Vec<(String, f64)> = item
            .iter()
            .map(|item| (item.stage.clone(), item.stats.subagents))
            .collect();
        assert_eq!(
            counts,
            [("unknown".to_owned(), 1.0), ("plan".to_owned(), 1.0)]
        );
    }

    #[test]
    fn merging_orders_by_lifecycle_and_unknown_stages_go_last() {
        let left = records(&[
            r#"{"kind":"stage","at":0,"stage":"zzz"}"#,
            r#"{"kind":"stage","at":10,"stage":"ci"}"#,
            r#"{"kind":"stage","at":20,"stage":"plan"}"#,
        ]);
        let item = per_workspace(&left, 30.0, 0.0, None, true);
        let order: Vec<String> = merged(&[item.clone(), item])
            .iter()
            .map(|item| format!("{}:{}", item.stage, item.entries))
            .collect();
        assert_eq!(order, ["plan:2", "ci:2", "zzz:2"]);
    }
}
