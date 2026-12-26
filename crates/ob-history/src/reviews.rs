//! Mob-review panels.

use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::num::num;
use crate::prices::{Prices, usage_cost};
use crate::record::{Finding, Record, Review, ReviewOutcome, Reviewer, Severity, measured_agents};

/// The panels kept in a window's cached view: the newest.
const REVIEW_CACHE_PANELS: usize = 300;
/// A reviewer's result file and its subagent's stop are within this long of each other.
const MATCH_WINDOW_MS: f64 = 20_000.0;
/// A panel's subagents all stopped this long before its aggregate at the most, for a record with no start time.
const PANEL_LOOKBACK_MS: f64 = 45.0 * 60_000.0;
/// The Skill call that started a panel is within this long before its aggregate.
const TRIGGER_LOOKBACK_MS: f64 = 3.0 * 3_600_000.0;

fn put(map: &mut Map<String, Value>, key: &str, value: Value) {
    map.insert(key.to_owned(), value);
}

fn text(string: &str) -> Value {
    Value::String(string.to_owned())
}

/// One subagent run: when it stopped (and started), what it used and cost.
struct Agent {
    start: Option<f64>,
    end: f64,
    tokens: Option<f64>,
    cost: Option<f64>,
}

/// One row per agent, from its `subagent` usage record and its start and stop hooks.
fn fold_agents(records: &[&Record], prices: Option<&Prices>) -> Vec<Agent> {
    let measured = measured_agents(records);
    let mut relevant: Vec<&Record> = records
        .iter()
        .copied()
        .filter(|rec| {
            matches!(rec, Record::Subagent(_))
                || matches!(rec, Record::Claude(ch) if ch.event == "SubagentStart" || ch.event == "SubagentStop")
        })
        .collect();
    relevant.sort_by(|left, second| left.at().total_cmp(&second.at()));
    let mut rows: Vec<Agent> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut started: HashMap<&str, f64> = HashMap::new();
    for rec in relevant {
        if let Record::Subagent(string) = rec {
            let slot = *index.entry(string.agent.as_str()).or_insert_with(|| {
                rows.push(Agent {
                    start: None,
                    end: string.at,
                    tokens: None,
                    cost: None,
                });
                crate::num::last_index(&rows)
            });
            let Some(row) = rows.get_mut(slot) else {
                continue;
            };
            let time = &string.usage.tokens;
            row.tokens = Some(time.input + time.cache_create + time.cache_read + time.output);
            if let Some(cost) = usage_cost(&string.usage, prices) {
                row.cost = Some(cost);
            }
        } else if let Record::Claude(ch) = rec {
            let Some(agent) = ch.agent.as_deref().filter(|left| !left.is_empty()) else {
                continue;
            };
            if ch.event == "SubagentStart" {
                started.insert(agent, ch.at);
                continue;
            }
            let begun = started.remove(agent);
            if ch.is_phantom_stop(begun.is_some(), &measured) {
                continue;
            }
            let slot = *index.entry(agent).or_insert_with(|| {
                rows.push(Agent {
                    start: None,
                    end: ch.at,
                    tokens: None,
                    cost: None,
                });
                crate::num::last_index(&rows)
            });
            if let (Some(begun), Some(row)) = (begun, rows.get_mut(slot)) {
                row.start = Some(begun);
            }
        }
    }
    rows
}

/// What a workspace's records give every one of its panels, read once.
struct Context<'a> {
    agents: Vec<Agent>,
    /// `Skill` calls (time, label) in file order.
    skills: Vec<(f64, &'a str)>,
    /// `review-outcome` records, oldest first.
    outcomes: Vec<&'a ReviewOutcome>,
}

impl<'a> Context<'a> {
    fn new(records: &[&'a Record], prices: Option<&Prices>) -> Self {
        let mut outcomes: Vec<&ReviewOutcome> = records
            .iter()
            .copied()
            .filter_map(|rec| {
                if let Record::ReviewOutcome(opts) = rec {
                    Some(opts)
                } else {
                    None
                }
            })
            .collect();
        outcomes.sort_by(|left, second| left.at.total_cmp(&second.at));
        Self {
            agents: fold_agents(records, prices),
            skills: records
                .iter()
                .copied()
                .filter_map(|rec| {
                    let Record::Claude(ch) = rec else {
                        return None;
                    };
                    if ch.event != "PreToolUse" || ch.tool.as_deref() != Some("Skill") {
                        return None;
                    }
                    ch.label
                        .as_deref()
                        .filter(|last| !last.is_empty())
                        .map(|last| (ch.at, last))
                })
                .collect(),
            outcomes,
        }
    }

    /// The newest of `ship-pr`, `review-pr` or `mob-review` before the panel; the first two win over the last.
    fn trigger(&self, at: f64) -> Option<&'static str> {
        let mut named: Vec<(f64, &str)> = self
            .skills
            .iter()
            .filter(|(time, _)| *time <= at && *time >= at - TRIGGER_LOOKBACK_MS)
            .map(|(time, label)| {
                let name = match label.find(':') {
                    Some(idx) if idx > 0 => label.get(idx.saturating_add(1)..).unwrap_or(label),
                    _ => label,
                };
                (*time, name)
            })
            .filter(|(_, name)| matches!(*name, "ship-pr" | "review-pr" | "mob-review"))
            .collect();
        named.sort_by(|left, second| second.0.total_cmp(&left.0));
        let outer = named
            .iter()
            .find(|(_, name)| *name != "mob-review")
            .or_else(|| named.first())?;
        match outer.1 {
            "ship-pr" => Some("ship-pr"),
            "review-pr" => Some("review-pr"),
            _ => Some("manual"),
        }
    }
}

/// A reviewer's tally with what enrichment filled in.
struct Tally<'a> {
    src: &'a Reviewer,
    tokens: Option<f64>,
    cost: Option<f64>,
    queue: Option<f64>,
}

/// A panel after enrichment.
struct Enriched<'a> {
    trigger: Option<&'a str>,
    started_at: Option<f64>,
    wall_ms: Option<f64>,
    cost: Option<f64>,
    derived: bool,
    reviewers: Vec<Tally<'a>>,
}

/// The agents that ended while the panel was running.
fn panel_of<'c>(rw: &Review, ctx: &'c Context<'_>) -> Vec<&'c Agent> {
    let from = rw
        .started_at
        .map_or(rw.at - PANEL_LOOKBACK_MS, |at| at - 5000.0);
    ctx.agents
        .iter()
        .filter(|lt| lt.end >= from && lt.end <= rw.at + 5000.0)
        .collect()
}

/// The earliest agent start, when at least two agents started.
fn panel_start(panel: &[&Agent]) -> Option<f64> {
    let starts: Vec<f64> = panel.iter().filter_map(|lt| lt.start).collect();
    (starts.len() >= 2).then(|| starts.iter().copied().fold(f64::INFINITY, f64::min))
}

/// The unused agent whose end is nearest `ended`, within the match window.
fn nearest_free(panel: &[&Agent], free: &[bool], ended: f64) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (kind, agent) in panel.iter().enumerate() {
        if !free.get(kind).copied().unwrap_or(false) {
            continue;
        }
        let gap = (agent.end - ended).abs();
        if gap <= MATCH_WINDOW_MS && best.is_none_or(|(_, group)| gap < group) {
            best = Some((kind, gap));
        }
    }
    best.map(|(kind, _)| kind)
}

/// Pair each reviewer that ended with the agent that ended nearest it, earliest ender first: (reviewer, agent) indexes.
fn pair_reviewers(rw: &Review, panel: &[&Agent]) -> Vec<(usize, usize)> {
    let mut free = vec![true; panel.len()];
    let end_of = |idx: usize| rw.reviewers.get(idx).and_then(|rv| rv.ended_at);
    let mut by_end: Vec<usize> = (0..rw.reviewers.len())
        .filter(|idx| end_of(*idx).is_some())
        .collect();
    by_end.sort_by(|lt, rt| {
        end_of(*lt)
            .unwrap_or(0.0)
            .total_cmp(&end_of(*rt).unwrap_or(0.0))
    });
    let mut pairs = Vec::new();
    for idx in by_end {
        let Some(kind) = end_of(idx).and_then(|ended| nearest_free(panel, &free, ended)) else {
            continue;
        };
        if let Some(slot) = free.get_mut(kind) {
            *slot = false;
        }
        pairs.push((idx, kind));
    }
    pairs
}

/// Fill what a reviewer lacks from the agent that ran it.
fn fill_from_agent(rv: &mut Tally<'_>, agent: &Agent, started_at: Option<f64>) {
    if rv.tokens.is_none() {
        rv.tokens = agent.tokens;
    }
    if rv.cost.is_none() {
        rv.cost = agent.cost;
    }
    if rv.queue.is_none()
        && let (Some(start), Some(plan)) = (agent.start, started_at)
        && start >= plan
    {
        rv.queue = Some(start - plan);
    }
}

/// Fill the reviewers from their matched agents; whether any matched.
fn fill_matches(out: &mut Enriched<'_>, rw: &Review, panel: &[&Agent]) -> bool {
    let mut changed = false;
    for (idx, kind) in pair_reviewers(rw, panel) {
        let (Some(agent), Some(rv)) = (panel.get(kind), out.reviewers.get_mut(idx)) else {
            continue;
        };
        fill_from_agent(rv, agent, out.started_at);
        // the reviewer is a fresh copy, so a match counts as a change even when nothing was filled in
        changed = true;
    }
    changed
}

fn enrich<'a>(rw: &'a Review, ctx: &Context<'_>) -> Enriched<'a> {
    let panel = panel_of(rw, ctx);
    let mut out = Enriched {
        trigger: rw.trigger.as_deref(),
        started_at: rw.started_at,
        wall_ms: rw.wall_ms,
        cost: rw.cost_usd,
        derived: false,
        reviewers: rw
            .reviewers
            .iter()
            .map(|rv| Tally {
                src: rv,
                tokens: rv.tokens,
                cost: rv.cost_usd,
                queue: rv.queue_ms,
            })
            .collect(),
    };
    let mut changed = false;
    let mut found_trigger: Option<&'static str> = None;

    if rw.trigger.is_none() {
        found_trigger = ctx.trigger(rw.at);
        changed |= found_trigger.is_some();
    }

    if rw.started_at.is_none()
        && let Some(first) = panel_start(&panel)
    {
        out.started_at = Some(first);
        out.wall_ms = Some((rw.at - first).max(0.0));
        changed = true;
    }

    changed |= fill_matches(&mut out, rw, &panel);

    let costs: Vec<f64> = out.reviewers.iter().filter_map(|rv| rv.cost).collect();
    if rw.cost_usd.is_none() && !costs.is_empty() {
        out.cost = Some(costs.iter().fold(0.0, |elem, other| elem + other));
        changed = true;
    }
    out.trigger = out.trigger.or(found_trigger);
    out.derived = changed;
    out
}

fn severity(string: &Severity) -> Value {
    let mut meta = Map::new();
    put(&mut meta, "changeRequested", num(string.change_requested));
    put(&mut meta, "nit", num(string.nit));
    put(&mut meta, "future", num(string.future));
    Value::Object(meta)
}

fn finding(func: &Finding, latest: &HashMap<&str, &str>) -> Value {
    let mut meta = Map::new();
    put(&mut meta, "id", text(&func.id));
    put(&mut meta, "severity", text(&func.severity));
    put(&mut meta, "category", text(&func.category));
    put(&mut meta, "file", text(&func.file));
    put(&mut meta, "line", num(func.line));
    put(&mut meta, "summary", text(&func.summary));
    put(
        &mut meta,
        "outcome",
        text(
            latest
                .get(func.id.as_str())
                .copied()
                .unwrap_or(&func.outcome),
        ),
    );
    Value::Object(meta)
}

/// Put a number under `key` when there is one.
fn put_number(meta: &mut Map<String, Value>, key: &str, val: Option<f64>) {
    if let Some(val) = val {
        put(meta, key, num(val));
    }
}

/// Put some text under `key` when there is any.
fn put_text(meta: &mut Map<String, Value>, key: &str, val: Option<&str>) {
    if let Some(val) = val {
        put(meta, key, text(val));
    }
}

/// Put the enriched number under `key` when the record had its own (`had`) or lacked one (not `had`).
fn put_enriched(
    meta: &mut Map<String, Value>,
    key: &str,
    recorded: Option<f64>,
    enriched: Option<f64>,
    had: bool,
) {
    if recorded.is_some() == had {
        put_number(meta, key, enriched);
    }
}

fn reviewer(time: &Tally<'_>, latest: &HashMap<&str, &str>) -> Value {
    let string = time.src;
    let mut meta = Map::new();
    put(&mut meta, "name", text(&string.name));
    put(&mut meta, "inScope", Value::Bool(string.in_scope));
    put(&mut meta, "found", severity(&string.found));
    put(&mut meta, "kept", severity(&string.kept));
    put_text(&mut meta, "status", string.status.as_deref());
    put_text(&mut meta, "reason", string.reason.as_deref());
    for (key, val) in [
        ("startedAt", string.started_at),
        ("endedAt", string.ended_at),
        ("ms", string.ms),
    ] {
        put_number(&mut meta, key, val);
    }
    put_enriched(&mut meta, "queueMs", string.queue_ms, time.queue, true);
    put_text(&mut meta, "effort", string.effort.as_deref());
    put_text(&mut meta, "model", string.model.as_deref());
    put_enriched(&mut meta, "tokens", string.tokens, time.tokens, true);
    put_enriched(&mut meta, "costUsd", string.cost_usd, time.cost, true);
    if let Some(list) = &string.findings {
        put(
            &mut meta,
            "findings",
            Value::Array(list.iter().map(|func| finding(func, latest)).collect()),
        );
    }
    // keys the record lacked and enrichment filled in come after the ones it had
    put_enriched(&mut meta, "tokens", string.tokens, time.tokens, false);
    put_enriched(&mut meta, "costUsd", string.cost_usd, time.cost, false);
    put_enriched(&mut meta, "queueMs", string.queue_ms, time.queue, false);
    Value::Object(meta)
}

/// One top-level key of the enriched record; none for a key the typed record does not hold.
fn field(key: &str, rec: &Review, err: &Enriched<'_>, reviewers: &[Value]) -> Option<Value> {
    let str_of = |val: &Option<String>| val.as_deref().map(text);
    let flag = |val: Option<bool>| val.map(Value::Bool);
    match key {
        "kind" => Some(text("review")),
        "at" => Some(num(rec.at)),
        "repo" => str_of(&rec.repo),
        "branch" => str_of(&rec.branch),
        "head" => str_of(&rec.head),
        "tree" => str_of(&rec.tree),
        "pr" => rec.pr.map(num),
        "lines" => rec.lines.map(num),
        "own" => Some(Value::Bool(rec.own)),
        "reviewers" => Some(Value::Array(reviewers.to_vec())),
        "skipped" => Some(Value::Array(
            rec.skipped.iter().map(|string| text(string)).collect(),
        )),
        "run" => str_of(&rec.run),
        "base" => str_of(&rec.base),
        "trigger" => err.trigger.map(text),
        "startedAt" => err.started_at.map(num),
        "wallMs" => err.wall_ms.map(num),
        "status" => str_of(&rec.status),
        "skippedWhy" => rec.skipped_why.as_ref().map(|list| {
            Value::Array(
                list.iter()
                    .map(|weight| {
                        let mut meta = Map::new();
                        put(&mut meta, "name", text(&weight.name));
                        put(&mut meta, "reason", text(&weight.reason));
                        Value::Object(meta)
                    })
                    .collect(),
            )
        }),
        "codeReview" => flag(rec.code_review),
        "panel" => str_of(&rec.panel),
        "costUsd" => err.cost.map(num),
        "derived" => flag(if err.derived { Some(true) } else { rec.derived }),
        _ => None,
    }
}

/// The record's JSON, enriched, with outcomes applied too when `apply`.
fn record_json(rec: &Review, ctx: &Context<'_>, apply: bool) -> Value {
    let err = enrich(rec, ctx);
    let mut latest: HashMap<&str, &str> = HashMap::new();
    if let Some(run) = rec.run.as_deref().filter(|_| apply) {
        for opts in ctx
            .outcomes
            .iter()
            .filter(|opts| opts.run == run && opts.at >= rec.at)
        {
            for item in &opts.outcomes {
                latest.insert(item.id.as_str(), item.outcome.as_str());
            }
        }
    }
    let reviewers: Vec<Value> = err
        .reviewers
        .iter()
        .map(|time| reviewer(time, &latest))
        .collect();
    let mut meta = Map::new();
    // the enum's tag is consumed before the line reaches `Review`, so `kind` has no recorded place: it follows `at` when that opens the line, else leads
    let kind_at = usize::from(rec.keys.first().is_some_and(|kind| kind == "at"));
    let mut keys: Vec<&str> = rec.keys.iter().map(String::as_str).collect();
    keys.insert(kind_at.min(keys.len()), "kind");
    for key in keys {
        if let Some(val) = field(key, rec, &err, &reviewers) {
            put(&mut meta, key, val);
        }
    }
    for key in ["trigger", "startedAt", "wallMs", "costUsd", "derived"] {
        if !meta.contains_key(key)
            && let Some(val) = field(key, rec, &err, &reviewers)
        {
            put(&mut meta, key, val);
        }
    }
    Value::Object(meta)
}

/// One panel of a workspace: every time it was recorded, and its newest record enriched.
#[derive(Debug)]
pub(crate) struct Panel {
    /// `repo:tree`, which runs on the same tree share; none for a record with no tree.
    key: Option<String>,
    /// When it was recorded and at which place in the history, ascending.
    seen: Vec<(f64, usize)>,
    record: Box<str>,
}

struct Slot<'a> {
    key: Option<String>,
    seen: Vec<(f64, usize)>,
    newest: &'a Review,
}

fn by_seen(first: (f64, usize), second: (f64, usize)) -> Ordering {
    first.0.total_cmp(&second.0).then(first.1.cmp(&second.1))
}

/// The slots of the panels that ran, one per key, in the order first recorded.
struct Slots<'a> {
    position: HashMap<String, usize>,
    list: Vec<Slot<'a>>,
}

impl<'a> Slots<'a> {
    fn with(mut self, idx: usize, review: &'a Review) -> Self {
        if matches!(review.status.as_deref(), Some("mark-reused" | "skipped")) {
            return self;
        }
        let key = review
            .tree
            .as_deref()
            .filter(|tree| !tree.is_empty())
            .map(|tree| format!("{}:{tree}", review.repo.as_deref().unwrap_or("")));
        let known = key.as_ref().and_then(|key| self.position.get(key).copied());
        if let Some(slot) = known.and_then(|at| self.list.get_mut(at)) {
            slot.add(idx, review);
            return self;
        }
        if let Some(key) = &key {
            self.position.insert(key.clone(), self.list.len());
        }
        self.list.push(Slot {
            key,
            seen: vec![(review.at, idx)],
            newest: review,
        });
        self
    }
}

impl<'a> Slot<'a> {
    fn add(&mut self, idx: usize, review: &'a Review) {
        self.seen.push((review.at, idx));
        if review.at.total_cmp(&self.newest.at).is_ge() {
            self.newest = review;
        }
    }

    fn first(&self) -> (f64, usize) {
        self.seen.first().copied().unwrap_or((0.0, 0))
    }
}

/// The panels of one workspace that a window can show, at most `REVIEW_CACHE_PANELS`, newest first; `records` is its whole
/// history.
pub(crate) fn panels(records: &[Record], prices: Option<&Prices>) -> Vec<Panel> {
    let empty = Slots {
        position: HashMap::new(),
        list: Vec::new(),
    };
    let mut slots = records
        .iter()
        .enumerate()
        .fold(empty, |slots, (idx, rec)| {
            if let Record::Review(review) = rec {
                slots.with(idx, review)
            } else {
                slots
            }
        })
        .list;
    for slot in &mut slots {
        slot.seen.sort_by(|left, second| by_seen(*left, *second));
    }
    slots.sort_by(|left, second| {
        second
            .newest
            .at
            .total_cmp(&left.newest.at)
            .then_with(|| by_seen(left.first(), second.first()))
    });
    slots.truncate(REVIEW_CACHE_PANELS);
    if slots.is_empty() {
        return Vec::new();
    }
    let refs: Vec<&Record> = records.iter().collect();
    let ctx = Context::new(&refs, prices);
    slots
        .into_iter()
        .map(|slot| Panel {
            record: record_json(slot.newest, &ctx, true)
                .to_string()
                .into_boxed_str(),
            key: slot.key,
            seen: slot.seen,
        })
        .collect()
}

/// A time a panel was recorded: when, in which workspace, and where in its history.
type Place = (f64, usize, usize);

fn by_place(first: Place, second: Place) -> Ordering {
    first
        .0
        .total_cmp(&second.0)
        .then((first.1, first.2).cmp(&(second.1, second.2)))
}

/// A panel in a window, across workspaces.
struct Shown<'a> {
    first: Place,
    newest: Place,
    ws: &'a str,
    record: &'a str,
}

impl<'a> Shown<'a> {
    /// The panel of the `order`th workspace as a window from `since` sees it, none when it did not run in it.
    fn new(order: usize, ws: &'a str, panel: &'a Panel, since: f64) -> Option<Self> {
        let &(first_at, first_idx) = panel.seen.iter().find(|(at, _)| *at >= since)?;
        let &(at, idx) = panel.seen.last()?;
        Some(Self {
            first: (first_at, order, first_idx),
            newest: (at, order, idx),
            ws,
            record: &panel.record,
        })
    }

    /// Both runs of one key: the earliest first and the latest newest.
    fn join(&mut self, other: &Self) {
        if by_place(other.first, self.first).is_lt() {
            self.first = other.first;
        }
        if by_place(other.newest, self.newest).is_gt() {
            self.newest = other.newest;
            self.ws = other.ws;
            self.record = other.record;
        }
    }
}

/// The newest panels of the window, as the JSON array of `WindowView.reviews`.
///
/// The panels of every workspace, in workspace order, that ran at or after `since`, newest first, at most
/// `REVIEW_CACHE_PANELS`; runs on one tree show once, as the newest.
#[must_use]
pub(crate) fn latest<'a>(all: impl Iterator<Item = (&'a str, &'a [Panel])>, since: f64) -> Value {
    let mut position: HashMap<&str, usize> = HashMap::new();
    let mut shown: Vec<Shown<'_>> = Vec::new();
    let found = all.enumerate().flat_map(|(order, (ws, list))| {
        list.iter().filter_map(move |panel| {
            Shown::new(order, ws, panel, since).map(|shown| (panel.key.as_deref(), shown))
        })
    });
    for (key, panel) in found {
        let known = key.and_then(|key| position.get(key).copied());
        if let Some(slot) = known.and_then(|at| shown.get_mut(at)) {
            slot.join(&panel);
            continue;
        }
        if let Some(key) = key {
            position.insert(key, shown.len());
        }
        shown.push(panel);
    }
    shown.sort_by(|left, second| by_place(left.first, second.first));
    shown.sort_by(|left, second| second.newest.0.total_cmp(&left.newest.0));
    shown.truncate(REVIEW_CACHE_PANELS);
    Value::Array(
        shown
            .into_iter()
            .map(|panel| {
                let mut meta = Map::new();
                put(&mut meta, "ws", text(panel.ws));
                let record = serde_json::from_str(panel.record).unwrap_or(Value::Null);
                put(&mut meta, "record", record);
                Value::Object(meta)
            })
            .collect(),
    )
}

/// Every panel at or after `since`.
///
/// Each workspace's records from 45 minutes before `since` give the
/// enrichment its context, and each review record in the window is enriched; every status is kept (the report counts reused marks).
#[must_use]
pub(crate) fn panels_since(
    all: &[(String, Vec<Record>)],
    prices: Option<&Prices>,
    since: f64,
) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for (ws, records) in all {
        let read: Vec<Record> = records
            .iter()
            .filter(|rec| rec.at() >= since - PANEL_LOOKBACK_MS)
            .cloned()
            .collect();
        let refs: Vec<&Record> = read.iter().collect();
        let ctx = Context::new(&refs, prices);
        for rec in &read {
            if let Record::Review(review) = rec
                && review.at >= since
            {
                out.push((ws.clone(), record_json(review, &ctx, true)));
            }
        }
    }
    out
}

/// Each review record of `records` enriched, in order, as the record's JSON.
pub(crate) fn enriched(records: &[&Record], prices: Option<&Prices>) -> Vec<Value> {
    let ctx = Context::new(records, prices);
    records
        .iter()
        .filter_map(|rec| {
            if let Record::Review(review) = rec {
                Some(record_json(review, &ctx, false))
            } else {
                None
            }
        })
        .collect()
}

/// Each review record enriched, with the outcomes recorded since.
pub(crate) fn panels_of(
    ws: &str,
    records: &[&Record],
    prices: Option<&Prices>,
) -> Vec<(String, Value)> {
    let ctx = Context::new(records, prices);
    records
        .iter()
        .filter_map(|rec| {
            if let Record::Review(review) = rec {
                Some((ws.to_owned(), record_json(review, &ctx, true)))
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn records(lines: &[&str]) -> Vec<Record> {
        lines
            .iter()
            .map(|last| serde_json::from_str(last).unwrap())
            .collect()
    }

    fn run(lines: &[&str], since: f64) -> Value {
        let list = panels(&records(lines), None);
        latest([("w", list.as_slice())].into_iter(), since)
    }

    const PANEL: &str = r#"{"kind":"review","at":100000,"own":true,"reviewers":[{"name":"a","inScope":true,"found":{"changeRequested":0,"nit":0,"future":0},"kept":{"changeRequested":0,"nit":0,"future":0},"endedAt":99000}],"skipped":[]}"#;

    #[test]
    fn a_panel_is_filled_in_from_the_skill_call_and_the_subagent_that_stopped_beside_it() {
        let got = run(
            &[
                PANEL,
                r#"{"kind":"claude","at":90000,"event":"PreToolUse","tool":"Skill","label":"overbridge:mob-review"}"#,
                r#"{"kind":"claude","at":91000,"event":"PreToolUse","tool":"Skill","label":"overbridge:ship-pr"}"#,
                r#"{"kind":"claude","at":80000,"event":"SubagentStart","agent":"s1"}"#,
                r#"{"kind":"claude","at":90000,"event":"SubagentStart","agent":"s2"}"#,
                r#"{"kind":"claude","at":98000,"event":"SubagentStop","agent":"s1"}"#,
                r#"{"kind":"subagent","at":98000,"agent":"s1","usage":{"input":1,"output":2,"cacheCreate":3,"cacheRead":4}}"#,
                r#"{"kind":"claude","at":97000,"event":"SubagentStop","agent":"s2"}"#,
            ],
            0.0,
        );
        assert_eq!(
            got,
            json!([{"ws":"w","record":{"kind":"review","at":100_000,"own":true,"reviewers":[{"name":"a","inScope":true,"found":{"changeRequested":0,"nit":0,"future":0},"kept":{"changeRequested":0,"nit":0,"future":0},"endedAt":99_000,"tokens":10,"queueMs":0}],"skipped":[],"trigger":"ship-pr","startedAt":80_000,"wallMs":20_000,"derived":true}}])
        );
    }

    #[test]
    fn a_phantom_stop_is_not_an_agent_to_pair_a_reviewer_with() {
        let owned = records(&[
            r#"{"kind":"claude","at":100,"event":"SubagentStop","agent":"real","atype":"general-purpose"}"#,
            r#"{"kind":"claude","at":101,"event":"SubagentStop","agent":"phantom"}"#,
        ]);
        let refs: Vec<&Record> = owned.iter().collect();
        let ends: Vec<f64> = fold_agents(&refs, None).iter().map(|row| row.end).collect();
        assert_eq!(ends, [100.0]);
    }

    #[test]
    fn a_rerun_of_a_tree_replaces_the_earlier_panel_and_reused_panels_are_dropped() {
        let panel = |at: u32, status: &str| {
            format!(
                r#"{{"kind":"review","at":{at},"repo":"r","tree":"t","status":"{status}","own":true,"reviewers":[],"skipped":[]}}"#
            )
        };
        let (left, second, ch) = (panel(1, "ok"), panel(2, "ok"), panel(3, "mark-reused"));
        let got = run(&[&left, &second, &ch], 0.0);
        let ats: Vec<&Value> = got
            .as_array()
            .unwrap()
            .iter()
            .map(|val| &val["record"]["at"])
            .collect();
        assert_eq!(ats, [&json!(2)]);
    }

    #[test]
    fn a_reviewer_keeps_why_it_has_no_result() {
        let panel = r#"{"kind":"review","at":10,"own":true,"reviewers":[{"name":"a","inScope":true,"found":{"changeRequested":0,"nit":0,"future":0},"kept":{"changeRequested":0,"nit":0,"future":0},"status":"failed","reason":"no result file"}],"skipped":[]}"#;
        let got = run(&[panel], 0.0);
        assert_eq!(
            got[0]["record"]["reviewers"][0]["reason"],
            json!("no result file")
        );
    }

    #[test]
    fn a_later_outcome_replaces_a_finding_outcome_of_its_run() {
        let panel = r#"{"kind":"review","at":10,"run":"x","own":true,"reviewers":[{"name":"a","inScope":true,"found":{"changeRequested":0,"nit":0,"future":0},"kept":{"changeRequested":0,"nit":0,"future":0},"findings":[{"id":"f","severity":"nit","category":"c","file":"a","line":1,"summary":"s","outcome":"open"}]}],"skipped":[]}"#;
        let got = run(
            &[
                panel,
                r#"{"kind":"review-outcome","at":9,"run":"x","outcomes":[{"id":"f","outcome":"early"}]}"#,
                r#"{"kind":"review-outcome","at":11,"run":"x","outcomes":[{"id":"f","outcome":"fixed"}]}"#,
            ],
            0.0,
        );
        assert_eq!(
            got[0]["record"]["reviewers"][0]["findings"][0]["outcome"],
            json!("fixed")
        );
    }
}
