//! Mob-review panels (`src/review-enrich.ts`, `src/review-metrics.ts`).

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::num::num;
use crate::prices::{Prices, usage_cost};
use crate::record::{Finding, Record, Review, ReviewOutcome, Reviewer, Severity, WsRecords};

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

fn text(s: &str) -> Value {
    Value::String(s.to_owned())
}

/// One subagent run of `foldHistory`: when it stopped (and started), what it used and cost.
struct Agent {
    start: Option<f64>,
    end: f64,
    tokens: Option<f64>,
    cost: Option<f64>,
}

/// `foldHistory(..).subagents`: one row per agent, from its `subagent` usage record and its start and stop hooks.
fn fold_agents(records: &[&Record], prices: Option<&Prices>) -> Vec<Agent> {
    let mut relevant: Vec<&Record> = records
        .iter()
        .copied()
        .filter(|r| match r {
            Record::Subagent(_) => true,
            Record::Claude(c) => c.event == "SubagentStart" || c.event == "SubagentStop",
            _ => false,
        })
        .collect();
    relevant.sort_by(|a, b| a.at().total_cmp(&b.at()));
    let mut rows: Vec<Agent> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut started: HashMap<&str, f64> = HashMap::new();
    for r in relevant {
        match r {
            Record::Subagent(s) => {
                let slot = *index.entry(s.agent.as_str()).or_insert_with(|| {
                    rows.push(Agent {
                        start: None,
                        end: s.at,
                        tokens: None,
                        cost: None,
                    });
                    rows.len() - 1
                });
                let Some(row) = rows.get_mut(slot) else {
                    continue;
                };
                let t = &s.usage.tokens;
                row.tokens = Some(t.input + t.cache_create + t.cache_read + t.output);
                if let Some(cost) = usage_cost(&s.usage, prices) {
                    row.cost = Some(cost);
                }
            }
            Record::Claude(c) => {
                let Some(agent) = c.agent.as_deref().filter(|a| !a.is_empty()) else {
                    continue;
                };
                if c.event == "SubagentStart" {
                    started.insert(agent, c.at);
                    continue;
                }
                let begun = started.remove(agent);
                let slot = *index.entry(agent).or_insert_with(|| {
                    rows.push(Agent {
                        start: None,
                        end: c.at,
                        tokens: None,
                        cost: None,
                    });
                    rows.len() - 1
                });
                if let (Some(begun), Some(row)) = (begun, rows.get_mut(slot)) {
                    row.start = Some(begun);
                }
            }
            _ => {}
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
            .filter_map(|r| match r {
                Record::ReviewOutcome(o) => Some(o),
                _ => None,
            })
            .collect();
        outcomes.sort_by(|a, b| a.at.total_cmp(&b.at));
        Self {
            agents: fold_agents(records, prices),
            skills: records
                .iter()
                .copied()
                .filter_map(|r| match r {
                    Record::Claude(c)
                        if c.event == "PreToolUse" && c.tool.as_deref() == Some("Skill") =>
                    {
                        c.label
                            .as_deref()
                            .filter(|l| !l.is_empty())
                            .map(|l| (c.at, l))
                    }
                    _ => None,
                })
                .collect(),
            outcomes,
        }
    }

    /// `triggerFrom`: the newest of `ship-pr`, `review-pr` or `mob-review` before the panel; the first two win over the last.
    fn trigger(&self, at: f64) -> Option<&'static str> {
        let mut named: Vec<(f64, &str)> = self
            .skills
            .iter()
            .filter(|(t, _)| *t <= at && *t >= at - TRIGGER_LOOKBACK_MS)
            .map(|(t, label)| {
                let name = match label.find(':') {
                    Some(i) if i > 0 => label.get(i + 1..).unwrap_or(label),
                    _ => label,
                };
                (*t, name)
            })
            .filter(|(_, name)| matches!(*name, "ship-pr" | "review-pr" | "mob-review"))
            .collect();
        named.sort_by(|a, b| b.0.total_cmp(&a.0));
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

/// A panel as `enrichReview` leaves it.
struct Enriched<'a> {
    trigger: Option<&'a str>,
    started_at: Option<f64>,
    wall_ms: Option<f64>,
    cost: Option<f64>,
    derived: bool,
    reviewers: Vec<Tally<'a>>,
}

fn enrich<'a>(r: &'a Review, ctx: &Context<'_>) -> Enriched<'a> {
    let from = r
        .started_at
        .map_or(r.at - PANEL_LOOKBACK_MS, |s| s - 5000.0);
    let panel: Vec<&Agent> = ctx
        .agents
        .iter()
        .filter(|a| a.end >= from && a.end <= r.at + 5000.0)
        .collect();
    let mut out = Enriched {
        trigger: r.trigger.as_deref(),
        started_at: r.started_at,
        wall_ms: r.wall_ms,
        cost: r.cost_usd,
        derived: false,
        reviewers: r
            .reviewers
            .iter()
            .map(|t| Tally {
                src: t,
                tokens: t.tokens,
                cost: t.cost_usd,
                queue: t.queue_ms,
            })
            .collect(),
    };
    let mut changed = false;
    let mut found_trigger: Option<&'static str> = None;

    if r.trigger.is_none() {
        found_trigger = ctx.trigger(r.at);
        changed |= found_trigger.is_some();
    }

    if r.started_at.is_none() {
        let starts: Vec<f64> = panel.iter().filter_map(|a| a.start).collect();
        if starts.len() >= 2 {
            let first = starts.iter().copied().fold(f64::INFINITY, f64::min);
            out.started_at = Some(first);
            out.wall_ms = Some((r.at - first).max(0.0));
            changed = true;
        }
    }

    let mut free = vec![true; panel.len()];
    let mut by_end: Vec<usize> = (0..r.reviewers.len())
        .filter(|i| r.reviewers.get(*i).is_some_and(|t| t.ended_at.is_some()))
        .collect();
    by_end.sort_by(|a, b| {
        let at = |i: &usize| r.reviewers.get(*i).and_then(|t| t.ended_at).unwrap_or(0.0);
        at(a).total_cmp(&at(b))
    });
    for i in by_end {
        let Some(ended) = r.reviewers.get(i).and_then(|t| t.ended_at) else {
            continue;
        };
        let mut best: Option<(usize, f64)> = None;
        for (k, agent) in panel.iter().enumerate() {
            if !free.get(k).copied().unwrap_or(false) {
                continue;
            }
            let gap = (agent.end - ended).abs();
            if gap <= MATCH_WINDOW_MS && best.is_none_or(|(_, g)| gap < g) {
                best = Some((k, gap));
            }
        }
        let Some((k, _)) = best else {
            continue;
        };
        if let Some(slot) = free.get_mut(k) {
            *slot = false;
        }
        let (Some(agent), Some(t)) = (panel.get(k), out.reviewers.get_mut(i)) else {
            continue;
        };
        if t.tokens.is_none() {
            t.tokens = agent.tokens;
        }
        if t.cost.is_none() {
            t.cost = agent.cost;
        }
        if t.queue.is_none()
            && let (Some(start), Some(plan)) = (agent.start, out.started_at)
            && start >= plan
        {
            t.queue = Some(start - plan);
        }
        // the reviewer is a fresh copy, so a match counts as a change even when nothing was filled in
        changed = true;
    }

    let costs: Vec<f64> = out.reviewers.iter().filter_map(|t| t.cost).collect();
    if r.cost_usd.is_none() && !costs.is_empty() {
        out.cost = Some(costs.iter().fold(0.0, |x, y| x + y));
        changed = true;
    }
    out.trigger = out.trigger.or(found_trigger);
    out.derived = changed;
    out
}

fn severity(s: &Severity) -> Value {
    let mut m = Map::new();
    put(&mut m, "changeRequested", num(s.change_requested));
    put(&mut m, "nit", num(s.nit));
    put(&mut m, "future", num(s.future));
    Value::Object(m)
}

fn finding(f: &Finding, latest: &HashMap<&str, &str>) -> Value {
    let mut m = Map::new();
    put(&mut m, "id", text(&f.id));
    put(&mut m, "severity", text(&f.severity));
    put(&mut m, "category", text(&f.category));
    put(&mut m, "file", text(&f.file));
    put(&mut m, "line", num(f.line));
    put(&mut m, "summary", text(&f.summary));
    put(
        &mut m,
        "outcome",
        text(latest.get(f.id.as_str()).copied().unwrap_or(&f.outcome)),
    );
    Value::Object(m)
}

fn reviewer(t: &Tally<'_>, latest: &HashMap<&str, &str>) -> Value {
    let s = t.src;
    let mut m = Map::new();
    put(&mut m, "name", text(&s.name));
    put(&mut m, "inScope", Value::Bool(s.in_scope));
    put(&mut m, "found", severity(&s.found));
    put(&mut m, "kept", severity(&s.kept));
    if let Some(v) = &s.status {
        put(&mut m, "status", text(v));
    }
    for (key, v) in [
        ("startedAt", s.started_at),
        ("endedAt", s.ended_at),
        ("ms", s.ms),
    ] {
        if let Some(v) = v {
            put(&mut m, key, num(v));
        }
    }
    if let (Some(_), Some(v)) = (s.queue_ms, t.queue) {
        put(&mut m, "queueMs", num(v));
    }
    if let Some(v) = &s.effort {
        put(&mut m, "effort", text(v));
    }
    if let Some(v) = &s.model {
        put(&mut m, "model", text(v));
    }
    if let (Some(_), Some(v)) = (s.tokens, t.tokens) {
        put(&mut m, "tokens", num(v));
    }
    if let (Some(_), Some(v)) = (s.cost_usd, t.cost) {
        put(&mut m, "costUsd", num(v));
    }
    if let Some(list) = &s.findings {
        put(
            &mut m,
            "findings",
            Value::Array(list.iter().map(|f| finding(f, latest)).collect()),
        );
    }
    // keys the record lacked and enrichment filled in come after the ones it had
    if s.tokens.is_none()
        && let Some(v) = t.tokens
    {
        put(&mut m, "tokens", num(v));
    }
    if s.cost_usd.is_none()
        && let Some(v) = t.cost
    {
        put(&mut m, "costUsd", num(v));
    }
    if s.queue_ms.is_none()
        && let Some(v) = t.queue
    {
        put(&mut m, "queueMs", num(v));
    }
    Value::Object(m)
}

/// One top-level key of the record as `enrichReview` leaves it; none for a key the typed record does not hold.
fn field(key: &str, r: &Review, e: &Enriched<'_>, reviewers: &[Value]) -> Option<Value> {
    let str_of = |v: &Option<String>| v.as_deref().map(text);
    let flag = |v: Option<bool>| v.map(Value::Bool);
    match key {
        "kind" => Some(text("review")),
        "at" => Some(num(r.at)),
        "repo" => str_of(&r.repo),
        "branch" => str_of(&r.branch),
        "head" => str_of(&r.head),
        "tree" => str_of(&r.tree),
        "pr" => r.pr.map(num),
        "lines" => r.lines.map(num),
        "own" => Some(Value::Bool(r.own)),
        "reviewers" => Some(Value::Array(reviewers.to_vec())),
        "skipped" => Some(Value::Array(r.skipped.iter().map(|s| text(s)).collect())),
        "run" => str_of(&r.run),
        "base" => str_of(&r.base),
        "trigger" => e.trigger.map(text),
        "startedAt" => e.started_at.map(num),
        "wallMs" => e.wall_ms.map(num),
        "status" => str_of(&r.status),
        "skippedWhy" => r.skipped_why.as_ref().map(|list| {
            Value::Array(
                list.iter()
                    .map(|w| {
                        let mut m = Map::new();
                        put(&mut m, "name", text(&w.name));
                        put(&mut m, "reason", text(&w.reason));
                        Value::Object(m)
                    })
                    .collect(),
            )
        }),
        "codeReview" => flag(r.code_review),
        "panel" => str_of(&r.panel),
        "costUsd" => e.cost.map(num),
        "derived" => flag(if e.derived { Some(true) } else { r.derived }),
        _ => None,
    }
}

/// `enrichReview(r, all)`, and with `apply` `applyOutcomes(.., all)` too, as the JSON of the record.
fn record_json(r: &Review, ctx: &Context<'_>, apply: bool) -> Value {
    let e = enrich(r, ctx);
    let mut latest: HashMap<&str, &str> = HashMap::new();
    if let Some(run) = r.run.as_deref().filter(|_| apply) {
        for o in ctx.outcomes.iter().filter(|o| o.run == run && o.at >= r.at) {
            for item in &o.outcomes {
                latest.insert(item.id.as_str(), item.outcome.as_str());
            }
        }
    }
    let reviewers: Vec<Value> = e.reviewers.iter().map(|t| reviewer(t, &latest)).collect();
    let mut m = Map::new();
    // the enum's tag is consumed before the line reaches `Review`, so `kind` has no recorded place: it follows `at` when that opens the line, else leads
    let kind_at = usize::from(r.keys.first().is_some_and(|k| k == "at"));
    let mut keys: Vec<&str> = r.keys.iter().map(String::as_str).collect();
    keys.insert(kind_at.min(keys.len()), "kind");
    for key in keys {
        if let Some(v) = field(key, r, &e, &reviewers) {
            put(&mut m, key, v);
        }
    }
    for key in ["trigger", "startedAt", "wallMs", "costUsd", "derived"] {
        if !m.contains_key(key)
            && let Some(v) = field(key, r, &e, &reviewers)
        {
            put(&mut m, key, v);
        }
    }
    Value::Object(m)
}

/// A panel that ran and is in the window, before enrichment.
struct Candidate<'a> {
    ws: usize,
    review: &'a Review,
}

/// The newest panels of the window, as the JSON array of `WindowView.reviews`: `latestPanels` over `panelsOf(ws, all records, prices)`
/// of each workspace in `within` (index-aligned with `all`), kept when at or after `since`, newest first, at most `REVIEW_CACHE_PANELS`.
#[must_use]
pub fn latest(
    within: &[WsRecords<'_>],
    all: &[(String, Vec<Record>)],
    prices: Option<&Prices>,
    since: f64,
) -> Value {
    // enrichment never changes the fields the selection reads, so select first and enrich only the survivors
    let mut kept: Vec<Candidate<'_>> = Vec::new();
    for (i, (_, records)) in all.iter().enumerate().take(within.len()) {
        for r in records {
            if let Record::Review(review) = r
                && review.at >= since
                && !matches!(review.status.as_deref(), Some("mark-reused" | "skipped"))
            {
                kept.push(Candidate { ws: i, review });
            }
        }
    }
    kept.sort_by(|a, b| a.review.at.total_cmp(&b.review.at));
    let mut position: HashMap<String, usize> = HashMap::new();
    let mut slots: Vec<Candidate<'_>> = Vec::new();
    for (i, c) in kept.into_iter().enumerate() {
        let key = match c.review.tree.as_deref().filter(|t| !t.is_empty()) {
            Some(tree) => format!("{}:{tree}", c.review.repo.as_deref().unwrap_or("")),
            None => format!("#{i}"),
        };
        if let Some(p) = position.get(&key) {
            if let Some(slot) = slots.get_mut(*p) {
                *slot = c;
            }
        } else {
            position.insert(key, slots.len());
            slots.push(c);
        }
    }
    slots.sort_by(|a, b| b.review.at.total_cmp(&a.review.at));
    slots.truncate(REVIEW_CACHE_PANELS);

    let mut contexts: HashMap<usize, Context<'_>> = HashMap::new();
    let mut out = Vec::with_capacity(slots.len());
    for c in &slots {
        let Some((ws, records)) = all.get(c.ws) else {
            continue;
        };
        let ctx = contexts.entry(c.ws).or_insert_with(|| {
            let refs: Vec<&Record> = records.iter().collect();
            Context::new(&refs, prices)
        });
        let mut m = Map::new();
        put(&mut m, "ws", text(ws));
        put(&mut m, "record", record_json(c.review, ctx, true));
        out.push(Value::Object(m));
    }
    Value::Array(out)
}

/// Every panel at or after `since` as `reviewRecords` reads them: each workspace's records from 45 minutes before `since` give the
/// enrichment its context, and each review record in the window is enriched; every status is kept (the report counts reused marks).
#[must_use]
pub fn panels_since(
    all: &[(String, Vec<Record>)],
    prices: Option<&Prices>,
    since: f64,
) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for (ws, records) in all {
        let read: Vec<Record> = records
            .iter()
            .filter(|r| r.at() >= since - PANEL_LOOKBACK_MS)
            .cloned()
            .collect();
        let refs: Vec<&Record> = read.iter().collect();
        let ctx = Context::new(&refs, prices);
        for r in &read {
            if let Record::Review(review) = r
                && review.at >= since
            {
                out.push((ws.clone(), record_json(review, &ctx, true)));
            }
        }
    }
    out
}

/// `enrichReview(r, records, prices)` of each review record of `records`, in their order, as the record's JSON.
pub(crate) fn enriched(records: &[&Record], prices: Option<&Prices>) -> Vec<Value> {
    let ctx = Context::new(records, prices);
    records
        .iter()
        .filter_map(|r| match r {
            Record::Review(review) => Some(record_json(review, &ctx, false)),
            _ => None,
        })
        .collect()
}

/// `panelsOf(ws, records, prices)`: each review record enriched, with the outcomes recorded since.
pub(crate) fn panels_of(
    ws: &str,
    records: &[&Record],
    prices: Option<&Prices>,
) -> Vec<(String, Value)> {
    let ctx = Context::new(records, prices);
    records
        .iter()
        .filter_map(|r| match r {
            Record::Review(review) => Some((ws.to_owned(), record_json(review, &ctx, true))),
            _ => None,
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
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn run(lines: &[&str], since: f64) -> Value {
        let all = vec![("w".to_owned(), records(lines))];
        let within = [WsRecords {
            ws: "w",
            records: Vec::new(),
        }];
        latest(&within, &all, None, since)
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
    fn a_rerun_of_a_tree_replaces_the_earlier_panel_and_reused_panels_are_dropped() {
        let panel = |at: u32, status: &str| {
            format!(
                r#"{{"kind":"review","at":{at},"repo":"r","tree":"t","status":"{status}","own":true,"reviewers":[],"skipped":[]}}"#
            )
        };
        let (a, b, c) = (panel(1, "ok"), panel(2, "ok"), panel(3, "mark-reused"));
        let got = run(&[&a, &b, &c], 0.0);
        let ats: Vec<&Value> = got
            .as_array()
            .unwrap()
            .iter()
            .map(|v| &v["record"]["at"])
            .collect();
        assert_eq!(ats, [&json!(2)]);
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
